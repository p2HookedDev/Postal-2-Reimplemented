//! Sockets are non-blocking and live in a table beside the actor; a connect or a name lookup runs on a thread.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::thread::JoinHandle;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::interp::int;
use crate::native_id::group;
use crate::natives::{bool_arg, int_arg, set_out, str_arg};
use crate::states::Event;
use crate::travel::UrlParts;
use crate::{Error, Kind, LoaderRef, ObjectId, Value, Vm, classes};

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ELinkMode or None {
        Text = 0,
        Line = 1,
        Binary = 2,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum EReceiveMode or None {
        Manual = 0,
        Event = 1,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ELinkState or None {
        Initialized = 0,
        Ready = 1,
        Listening = 2,
        Connecting = 3,
        Connected = 4,
        ListenClosePending = 5,
        ConnectClosePending = 6,
        ListenClosing = 7,
        ConnectClosing = 8,
    }
}

const NO_SOCKET: i32 = -1;
const BIND_TRIES: i32 = 20;
pub(crate) const BYTES: usize = 255;
const READ_TEXT_BYTES: usize = 255;
const EVENT_TEXT_BYTES: usize = 999;
const EVENT_BINARY_BYTES: usize = 254;
const SEND_PIECE: usize = 512;
const DATAGRAM_TEXT_BYTES: usize = 4096;
const DATAGRAM_EVENT_BYTES: usize = 4095;
const LARGEST_DATAGRAM: usize = 65_536;
const LINE_END: &[u8] = b"\r\n";
const UNPRINTABLE: u8 = 0x7F;
const WSAEWOULDBLOCK: i32 = 10035;
const WSAEADDRINUSE: i32 = 10048;
const WSAECONNREFUSED: i32 = 10061;
const GAMESPY_GAME_NAME: &str = "postal2";
const GAMESPY_KEY: &[u8] = b"yw3R9c";
const GAMESPY_CHALLENGE: usize = 6;
const BROADCAST: &str = "255.255.255.255";
const HOST_NAME_VARIABLES: [&str; 2] = ["COMPUTERNAME", "HOSTNAME"];
const BIND_ALREADY: &str = "BindPort: already bound";
const BIND_FAILED: &str = "BindPort: bind failed";
const CLOSE_FAILED: &str = "Close: Error while attempting to close socket.";
const READ_TEXT_FAILED: &str = "ReadText: Error reading text.";
const READ_BINARY_FAILED: &str = "ReadBinary: Error reading bytes.";
const SEND_TEXT_FAILED: &str = "SentText: sendto failed";

#[derive(Default)]
pub(crate) struct Links {
    entries: FxHashMap<ObjectId, Entry>,
    next_handle: i32,
    last_error: i32,
    bind_to: Option<Ipv4Addr>,
}

#[derive(Default)]
struct Entry {
    socket: Option<Socket>,
    remote: Option<TcpStream>,
    queue: Vec<u8>,
    lookup: Option<Lookup>,
}

enum Socket {
    Listener(TcpListener),
    Connecting(JoinHandle<io::Result<TcpStream>>),
    /// Retail's link stays connecting with no event: on Windows a refused connect never becomes writable.
    Refused,
    Stream(TcpStream),
    Datagram(UdpSocket),
}

struct Lookup {
    host: String,
    answer: JoinHandle<Result<Ipv4Addr, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Tcp,
    Udp,
}

impl Entry {
    fn own_stream(&self) -> Option<&TcpStream> {
        match &self.socket {
            Some(Socket::Stream(stream)) => Some(stream),
            _ => None,
        }
    }

    fn data_stream(&self) -> Option<&TcpStream> {
        self.remote.as_ref().or_else(|| self.own_stream())
    }
}

impl Links {
    pub(crate) fn close(&mut self, link: ObjectId) {
        self.entries.remove(&link);
    }

    pub(crate) fn forget(&mut self, gone: &FxHashSet<ObjectId>) {
        self.entries.retain(|link, _| !gone.contains(link));
    }

    fn entry(&mut self, link: ObjectId) -> &mut Entry {
        self.entries.entry(link).or_default()
    }

    fn with_socket(&mut self, link: ObjectId) -> Option<&mut Entry> {
        self.entries.get_mut(&link).filter(|entry| entry.socket.is_some())
    }

    fn handle(&mut self) -> i32 {
        self.next_handle += 1;
        self.next_handle
    }

    fn note<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if let Err(error) = &result {
            self.last_error = winsock_code(error);
        }
        result
    }

    fn bind(&mut self, link: ObjectId, protocol: Protocol, wanted: i32, tries: i32) -> Option<(i32, u16)> {
        let address = self.bind_to.unwrap_or(Ipv4Addr::UNSPECIFIED);
        let (port, (socket, bound)) = (0..tries).find_map(|step| {
            let port = wanted.checked_add(step)?;
            let bound = bind_socket(protocol, SocketAddrV4::new(address, u16::try_from(port).ok()?));
            self.note(bound).ok().map(|bound| (port, bound))
        })?;
        self.entry(link).socket = Some(socket);
        Some((port, bound))
    }

    fn connect(&mut self, link: ObjectId, to: SocketAddrV4) {
        let entry = self.entry(link);
        entry.socket = Some(Socket::Connecting(std::thread::spawn(move || TcpStream::connect(to))));
        entry.queue.clear();
    }

    fn connected_now(&mut self, link: ObjectId) -> bool {
        let Some(Entry { socket: Some(socket), .. }) = self.entries.get_mut(&link) else { return false };
        if !matches!(socket, Socket::Connecting(thread) if thread.is_finished()) {
            return false;
        }
        let Socket::Connecting(thread) = std::mem::replace(socket, Socket::Refused) else { return false };
        match thread.join() {
            Ok(Ok(stream)) => {
                stream.set_nonblocking(true).ok();
                *socket = Socket::Stream(stream);
                true
            }
            Ok(Err(error)) => {
                self.last_error = winsock_code(&error);
                false
            }
            Err(_) => false,
        }
    }

    fn accept(&self, listener: ObjectId) -> Option<(TcpStream, SocketAddrV4)> {
        let Some(Socket::Listener(socket)) = &self.entries.get(&listener)?.socket else { return None };
        let (stream, SocketAddr::V4(peer)) = socket.accept().ok()? else { return None };
        stream.set_nonblocking(true).ok()?;
        Some((stream, peer))
    }

    fn readable(&self, link: ObjectId) -> bool {
        let Some(entry) = self.entries.get(&link) else { return false };
        let mut probe = [0; 1];
        let peeked = match (&entry.socket, entry.data_stream()) {
            (Some(Socket::Datagram(socket)), _) => socket.peek_from(&mut probe).map(drop),
            (_, Some(stream)) => stream.peek(&mut probe).map(drop),
            _ => return false,
        };
        !matches!(peeked, Err(error) if error.kind() == ErrorKind::WouldBlock)
    }

    fn writable(&self, link: ObjectId, listening: bool) -> bool {
        let Some(entry) = self.entries.get(&link) else { return false };
        let stream = if listening { entry.data_stream() } else { entry.own_stream() };
        stream.is_some_and(|stream| matches!(stream.take_error(), Ok(None)))
    }

    fn receive(&mut self, link: ObjectId, most: usize) -> Option<io::Result<Vec<u8>>> {
        let mut stream = self.entries.get(&link)?.data_stream()?;
        let mut buffer = vec![0; most];
        let read = stream.read(&mut buffer);
        Some(self.note(read).map(|size| {
            buffer.truncate(size);
            buffer
        }))
    }

    /// One datagram cut to `most` bytes, read whole first: a short read loses its sender on Windows.
    fn receive_from(&mut self, link: ObjectId, most: usize) -> Option<(Vec<u8>, SocketAddrV4)> {
        let Some(Socket::Datagram(socket)) = &self.entries.get(&link)?.socket else { return None };
        let mut buffer = vec![0; LARGEST_DATAGRAM];
        let received = socket.recv_from(&mut buffer);
        let (size, SocketAddr::V4(from)) = self.note(received).ok()? else { return None };
        buffer.truncate(size.min(most));
        Some((buffer, from))
    }

    fn send_to(&mut self, link: ObjectId, (addr, port): (Ipv4Addr, i32), bytes: &[u8]) -> Option<bool> {
        let Some(Socket::Datagram(socket)) = &self.entries.get(&link)?.socket else { return None };
        let sent = socket.send_to(bytes, SocketAddrV4::new(addr, port as u16));
        Some(self.note(sent).is_ok())
    }

    fn send(&mut self, link: ObjectId, state: Option<ELinkState>, bytes: &[u8]) -> i32 {
        let Some(entry) = self.with_socket(link) else { return 0 };
        entry.queue.extend_from_slice(bytes);
        self.flush(link, state);
        byte_count(bytes)
    }

    fn flush(&mut self, link: ObjectId, state: Option<ELinkState>) {
        use ELinkState::{ConnectClosePending, Connected, ListenClosePending, Listening};
        if !matches!(state, Some(Listening | Connected | ListenClosePending | ConnectClosePending)) {
            return;
        }
        let Some(entry) = self.entries.get_mut(&link) else { return };
        while !entry.queue.is_empty() {
            let piece = entry.queue.len().min(SEND_PIECE);
            let Some(mut stream) = entry.data_stream() else { return };
            match stream.write(&entry.queue[..piece]) {
                Ok(0) => return,
                Ok(sent) => {
                    entry.queue.drain(..sent);
                }
                Err(error) => {
                    self.last_error = winsock_code(&error);
                    return;
                }
            }
        }
    }

    fn ended(&mut self, link: ObjectId, listening: bool) -> bool {
        let Some(entry) = self.entries.get_mut(&link) else { return false };
        let stream = if listening { entry.remote.as_ref() } else { entry.own_stream() };
        let Some(stream) = stream else { return false };
        let ended = match stream.peek(&mut [0; 1]) {
            Ok(size) => size == 0,
            Err(error) => error.kind() != ErrorKind::WouldBlock,
        };
        if ended && listening {
            entry.remote = None;
        } else if ended {
            entry.socket = None;
        }
        ended
    }

    fn lookup_done(&mut self, link: ObjectId) -> Option<(String, Result<Ipv4Addr, String>)> {
        let entry = self.entries.get_mut(&link)?;
        if !entry.lookup.as_ref()?.answer.is_finished() {
            return None;
        }
        let lookup = entry.lookup.take()?;
        let answer = lookup.answer.join().ok()?;
        Some((lookup.host, answer))
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn construct_link(&mut self, link: ObjectId) {
        for field in [classes::InternetLink::Socket, classes::InternetLink::RemoteSocket] {
            self.store.set(link, field, Value::Int(NO_SOCKET));
        }
        for field in [classes::InternetLink::Port, classes::InternetLink::DataPending] {
            self.store.set(link, field, Value::Int(0));
        }
        self.store.set(link, classes::InternetLink::LinkMode, Value::Byte(ELinkMode::Text as u8));
        self.store.set(link, classes::InternetLink::ReceiveMode, Value::Byte(EReceiveMode::Event as u8));
        self.set_link_state(link, ELinkState::Initialized);
    }

    pub(crate) fn internet_native(&mut self, native: group::Internet, link: ObjectId, args: &mut [Value]) -> Result<Option<Value>, Error> {
        use group::Internet as N;
        let value = match native {
            N::GameSpyGameName => Value::Str(GAMESPY_GAME_NAME.into()),
            N::GameSpyValidate => Value::Str(gamespy_validate(str_arg(args, 0)).into()),
            N::GetLastError => Value::Int(self.host.links.last_error),
            N::GetLocalIP => {
                set_out(args, 0, ip_value(local_ip().unwrap_or(Ipv4Addr::UNSPECIFIED), 0));
                return Ok(None);
            }
            N::IpAddrToString => {
                let (addr, port) = ip_arg(args, 0);
                Value::Str(format!("{addr}:{port}").into())
            }
            N::IsDataPending => Value::Bool(self.store.read_or(link, classes::InternetLink::DataPending, 0) != 0),
            N::ParseURL => {
                let parts = UrlParts::parse(str_arg(args, 0), &self.url_defaults());
                set_out(args, 1, Value::Str(parts.host.into()));
                set_out(args, 2, Value::Int(parts.port));
                set_out(args, 3, Value::Str(parts.map.into()));
                set_out(args, 4, Value::Str(parts.portal.into()));
                Value::Bool(true)
            }
            N::Resolve => {
                self.resolve_domain(link, str_arg(args, 0))?;
                return Ok(None);
            }
            N::StringToIpAddr => {
                let addr = inet_addr(str_arg(args, 0));
                if let Some(addr) = addr {
                    set_out(args, 1, ip_value(addr, 0));
                }
                Value::Bool(addr.is_some())
            }
        };
        Ok(Some(value))
    }

    pub(crate) fn link_native(&mut self, native: group::Link, link: ObjectId, args: &mut [Value]) -> Value {
        if self.store.is_a(link, Kind::UdpLink) { self.udp_native(native, link, args) } else { self.tcp_native(native, link, args) }
    }

    fn tcp_native(&mut self, native: group::Link, link: ObjectId, args: &mut [Value]) -> Value {
        use ELinkState::{Connected, Connecting, Initialized, ListenClosing, Listening, Ready};
        use group::Link as N;
        let state = self.link_state(link);
        match native {
            N::BindPort => Value::Int(self.bind_port(link, Protocol::Tcp, args)),
            N::Listen => Value::Bool(match state {
                _ if self.host.links.with_socket(link).is_none() => true,
                Some(Ready | ListenClosing) => {
                    self.host.links.entry(link).queue.clear();
                    self.set_link_state(link, Listening);
                    true
                }
                _ => false,
            }),
            N::Open => Value::Bool(match state {
                _ if self.host.links.with_socket(link).is_none() => true,
                Some(Ready) => {
                    let (addr, port) = ip_arg(args, 0);
                    self.host.links.connect(link, SocketAddrV4::new(addr, port as u16));
                    self.set_link_state(link, Connecting);
                    true
                }
                _ => false,
            }),
            N::Close => {
                self.close_link(link, state);
                Value::Bool(true)
            }
            N::IsConnected => Value::Bool(state != Some(Initialized) && self.host.links.writable(link, state == Some(Listening))),
            N::SendText => {
                let mut bytes = ansi_bytes(str_arg(args, 0));
                if self.link_mode(link) == Some(ELinkMode::Line) {
                    bytes.extend_from_slice(LINE_END);
                }
                Value::Int(self.host.links.send(link, state, &bytes))
            }
            N::SendBinary => Value::Int(self.host.links.send(link, state, &bytes_arg(args, 1)[..count_arg(args, 0)])),
            N::ReadText | N::ReadBinary if !matches!(state, Some(Listening | Connected)) => Value::Int(0),
            N::ReadText => {
                let Some(bytes) = self.tcp_read(link, READ_TEXT_BYTES, READ_TEXT_FAILED) else { return Value::Int(0) };
                set_out(args, 0, Value::Str(text_of(&bytes).into()));
                Value::Int(byte_count(&bytes))
            }
            N::ReadBinary => {
                let Some(bytes) = self.tcp_read(link, count_arg(args, 0), READ_BINARY_FAILED) else { return Value::Int(0) };
                write_bytes(args, 1, &bytes);
                Value::Int(byte_count(&bytes))
            }
        }
    }

    fn udp_native(&mut self, native: group::Link, link: ObjectId, args: &mut [Value]) -> Value {
        use group::Link as N;
        match native {
            N::BindPort => Value::Int(self.bind_port(link, Protocol::Udp, args)),
            N::SendText => {
                let sent = self.host.links.send_to(link, ip_arg(args, 0), &ansi_bytes(str_arg(args, 1)));
                if sent == Some(false) {
                    self.diagnostics.log.push(SEND_TEXT_FAILED.to_owned());
                }
                Value::Bool(sent != Some(false))
            }
            // Retail's inverted answer: true when the send fails, false when it is sent or there is no socket.
            N::SendBinary => Value::Bool(self.host.links.send_to(link, ip_arg(args, 0), &bytes_arg(args, 2)[..count_arg(args, 1)]) == Some(false)),
            N::ReadText => {
                set_out(args, 1, Value::Str(String::new().into()));
                let Some((bytes, from)) = self.host.links.receive_from(link, DATAGRAM_TEXT_BYTES) else { return Value::Int(0) };
                set_out(args, 0, addr_value(from));
                set_out(args, 1, Value::Str(text_of(&bytes).into()));
                Value::Int(byte_count(&bytes))
            }
            N::ReadBinary => {
                let Some((bytes, from)) = self.host.links.receive_from(link, count_arg(args, 1)) else { return Value::Int(0) };
                set_out(args, 0, addr_value(from));
                write_bytes(args, 2, &bytes);
                Value::Int(byte_count(&bytes))
            }
            N::Close | N::IsConnected | N::Listen | N::Open => Value::Bool(false),
        }
    }

    fn bind_port(&mut self, link: ObjectId, protocol: Protocol, args: &[Value]) -> i32 {
        if self.host.links.with_socket(link).is_some() {
            self.diagnostics.log.push(BIND_ALREADY.to_owned());
            return 0;
        }
        let wanted = int_arg(args, 0);
        let tries = if bool_arg(args, 1) && wanted != 0 { BIND_TRIES } else { 1 };
        let Some((port, bound)) = self.host.links.bind(link, protocol, wanted, tries) else {
            self.diagnostics.log.push(BIND_FAILED.to_owned());
            return 0;
        };
        let handle = self.host.links.handle();
        self.store.set(link, classes::InternetLink::Socket, Value::Int(handle));
        self.store.set(link, classes::InternetLink::Port, Value::Int(port));
        if protocol == Protocol::Tcp {
            self.set_link_state(link, ELinkState::Ready);
        }
        i32::from(bound)
    }

    fn close_link(&mut self, link: ObjectId, state: Option<ELinkState>) {
        use ELinkState::{ConnectClosePending, Initialized, ListenClosePending, ListenClosing, Listening, Ready};
        let Some(entry) = self.host.links.with_socket(link) else { return };
        let next = match state {
            Some(Listening) if entry.remote.is_some() => ListenClosePending,
            Some(Listening) => ListenClosing,
            // Retail would wait to shut down a socket that never connected, logging the failure every tick.
            Some(Initialized | Ready) => {
                entry.socket = None;
                self.store.set(link, classes::InternetLink::Socket, Value::Int(NO_SOCKET));
                Initialized
            }
            _ => ConnectClosePending,
        };
        self.set_link_state(link, next);
    }

    fn tcp_read(&mut self, link: ObjectId, most: usize, failed: &str) -> Option<Vec<u8>> {
        match self.host.links.receive(link, most)? {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                if error.kind() != ErrorKind::WouldBlock {
                    self.diagnostics.log.push(failed.to_owned());
                }
                None
            }
        }
    }

    fn resolve_domain(&mut self, link: ObjectId, domain: &str) -> Result<(), Error> {
        if let Some(addr) = inet_addr(domain) {
            return self.event(link, Event::Resolved, [ip_value(addr, 0)]);
        }
        if domain == BROADCAST {
            return self.event(link, Event::ResolveFailed, Vec::new());
        }
        self.diagnostics.log.push(format!("Resolving {domain}..."));
        let host = domain.to_owned();
        let answer = std::thread::spawn(move || lookup(&host));
        self.host.links.entry(link).lookup = Some(Lookup { host: domain.to_owned(), answer });
        Ok(())
    }

    pub(crate) fn link_tick(&mut self, link: ObjectId) -> Result<(), Error> {
        if !self.host.links.entries.contains_key(&link) {
            return Ok(());
        }
        self.lookup_check(link)?;
        if self.store.is_a(link, Kind::TcpLink) {
            self.tcp_tick(link)
        } else if self.store.is_a(link, Kind::UdpLink) {
            self.poll(link, Protocol::Udp)
        } else {
            Ok(())
        }
    }

    fn lookup_check(&mut self, link: ObjectId) -> Result<(), Error> {
        let Some((host, answer)) = self.host.links.lookup_done(link) else { return Ok(()) };
        match answer {
            Ok(addr) => {
                self.diagnostics.log.push(format!("Resolved {host} ({addr})"));
                self.event(link, Event::Resolved, [ip_value(addr, 0)])
            }
            Err(reason) => {
                self.diagnostics.log.push(format!("AInternetLink Resolve failed: {reason}"));
                self.event(link, Event::ResolveFailed, Vec::new())
            }
        }
    }

    fn tcp_tick(&mut self, link: ObjectId) -> Result<(), Error> {
        use ELinkState::{ConnectClosePending, Connected, Connecting, ListenClosePending, Listening};
        let state = self.link_state(link);
        if self.host.links.connected_now(link) && state == Some(Connecting) {
            self.set_link_state(link, Connected);
            self.event(link, Event::Opened, Vec::new())?;
        }
        match state {
            Some(Listening) => {
                self.accept_one(link)?;
                self.poll(link, Protocol::Tcp)?;
                self.host.links.flush(link, self.link_state(link));
            }
            Some(Connected) => {
                self.poll(link, Protocol::Tcp)?;
                self.host.links.flush(link, self.link_state(link));
            }
            Some(Connecting) => self.poll(link, Protocol::Tcp)?,
            Some(ListenClosePending | ConnectClosePending) => {
                self.poll(link, Protocol::Tcp)?;
                self.host.links.flush(link, self.link_state(link));
                self.shut_down(link);
            }
            _ => {}
        }
        self.close_check(link)
    }

    /// A connection nobody can take is closed (retail leaks it).
    fn accept_one(&mut self, listener: ObjectId) -> Result<(), Error> {
        let Some((stream, peer)) = self.host.links.accept(listener) else { return Ok(()) };
        let Some(accept_class) = self.store.read_or(listener, classes::TcpLink::AcceptClass, None) else {
            let entry = self.host.links.entry(listener);
            if entry.remote.is_some() {
                return Ok(());
            }
            entry.remote = Some(stream);
            let handle = self.host.links.handle();
            self.store.set(listener, classes::InternetLink::RemoteSocket, Value::Int(handle));
            self.store.set(listener, classes::TcpLink::RemoteAddr, addr_value(peer));
            return self.event(listener, Event::Accepted, Vec::new());
        };
        let class = self.class_of_object(accept_class)?.filter(|&class| self.class_is_a(class, Kind::TcpLink));
        let Some(class) = class else { return Ok(()) };
        // Retail spawns the child at the origin with no owner (unverified).
        let Some(child) = self.spawn_actor(class, None, None, [None, None])? else { return Ok(()) };
        self.host.links.entry(child).socket = Some(Socket::Stream(stream));
        let (handle, mode) = (self.host.links.handle(), self.store.read_or(listener, classes::InternetLink::LinkMode, 0u8));
        self.store.set(child, classes::InternetLink::Socket, Value::Int(handle));
        self.store.set(child, classes::InternetLink::LinkMode, Value::Byte(mode));
        self.store.set(child, classes::TcpLink::RemoteAddr, addr_value(peer));
        self.set_link_state(child, ELinkState::Connected);
        self.event(child, Event::Accepted, Vec::new())
    }

    fn poll(&mut self, link: ObjectId, protocol: Protocol) -> Result<(), Error> {
        match EReceiveMode::from_byte(self.store.read_or(link, classes::InternetLink::ReceiveMode, 0u8)) {
            Some(EReceiveMode::Manual) => {
                let pending = self.host.links.readable(link);
                self.store.set(link, classes::InternetLink::DataPending, Value::Int(i32::from(pending)));
                Ok(())
            }
            Some(EReceiveMode::Event) => {
                let Some(mode) = self.link_mode(link) else { return Ok(()) };
                let most = if mode == ELinkMode::Binary { EVENT_BINARY_BYTES } else { EVENT_TEXT_BYTES };
                let received = match protocol {
                    Protocol::Tcp => self.host.links.receive(link, most).and_then(Result::ok).map(|bytes| (bytes, None)),
                    Protocol::Udp => self.host.links.receive_from(link, DATAGRAM_EVENT_BYTES).map(|(bytes, from)| (bytes, Some(addr_value(from)))),
                };
                let Some((bytes, from)) = received else { return Ok(()) };
                let (event, data) = match mode {
                    ELinkMode::Text => (Event::ReceivedText, vec![Value::Str(text_of(&bytes).into())]),
                    ELinkMode::Line => (Event::ReceivedLine, vec![Value::Str(text_of(&bytes).into())]),
                    ELinkMode::Binary => (Event::ReceivedBinary, vec![Value::Int(byte_count(&bytes)), byte_array(&bytes)]),
                };
                self.event(link, event, from.into_iter().chain(data))
            }
            None => Ok(()),
        }
    }

    fn shut_down(&mut self, link: ObjectId) {
        use ELinkState::{ConnectClosePending, ConnectClosing, Initialized, ListenClosePending, ListenClosing};
        let state = self.link_state(link);
        let Some(entry) = self.host.links.entries.get_mut(&link).filter(|entry| entry.queue.is_empty()) else { return };
        let shut = match state {
            Some(ListenClosePending) => entry.remote.as_ref().map(|remote| (remote.shutdown(Shutdown::Both), ListenClosing)),
            Some(ConnectClosePending) => match &entry.socket {
                Some(Socket::Stream(stream)) => Some((stream.shutdown(Shutdown::Both), ConnectClosing)),
                Some(Socket::Connecting(_)) => None,
                _ => {
                    entry.socket = None;
                    self.store.set(link, classes::InternetLink::Socket, Value::Int(NO_SOCKET));
                    Some((Ok(()), Initialized))
                }
            },
            _ => None,
        };
        match shut {
            Some((Ok(()), next)) => self.set_link_state(link, next),
            Some((Err(_), _)) => self.diagnostics.log.push(CLOSE_FAILED.to_owned()),
            None => {}
        }
    }

    fn close_check(&mut self, link: ObjectId) -> Result<(), Error> {
        use ELinkState::{ConnectClosePending, ConnectClosing, Connected, Initialized, ListenClosePending, ListenClosing, Listening};
        let state = self.link_state(link);
        let listening = match state {
            Some(Listening | ListenClosePending | ListenClosing) => true,
            Some(Connected | ConnectClosePending | ConnectClosing) => false,
            _ => return Ok(()),
        };
        if !self.host.links.ended(link, listening) {
            return Ok(());
        }
        let field = if listening { classes::InternetLink::RemoteSocket } else { classes::InternetLink::Socket };
        self.store.set(link, field, Value::Int(NO_SOCKET));
        if state != Some(Listening) {
            self.set_link_state(link, Initialized);
        }
        self.event(link, Event::Closed, Vec::new())
    }

    fn link_state(&self, link: ObjectId) -> Option<ELinkState> {
        ELinkState::from_byte(self.store.read_or(link, classes::TcpLink::LinkState, 0u8))
    }

    fn set_link_state(&mut self, link: ObjectId, state: ELinkState) {
        self.store.set(link, classes::TcpLink::LinkState, Value::Byte(state as u8));
    }

    fn link_mode(&self, link: ObjectId) -> Option<ELinkMode> {
        ELinkMode::from_byte(self.store.read_or(link, classes::InternetLink::LinkMode, 0u8))
    }
}

fn winsock_code(error: &io::Error) -> i32 {
    match error.kind() {
        ErrorKind::WouldBlock => WSAEWOULDBLOCK,
        ErrorKind::AddrInUse => WSAEADDRINUSE,
        ErrorKind::ConnectionRefused => WSAECONNREFUSED,
        _ => error.raw_os_error().unwrap_or(0),
    }
}

fn bind_socket(protocol: Protocol, at: SocketAddrV4) -> io::Result<(Socket, u16)> {
    match protocol {
        Protocol::Tcp => {
            let listener = TcpListener::bind(at)?;
            listener.set_nonblocking(true)?;
            let port = listener.local_addr()?.port();
            Ok((Socket::Listener(listener), port))
        }
        Protocol::Udp => {
            let socket = UdpSocket::bind(at)?;
            socket.set_broadcast(true)?;
            socket.set_nonblocking(true)?;
            let port = socket.local_addr()?.port();
            Ok((Socket::Datagram(socket), port))
        }
    }
}

fn lookup(host: &str) -> Result<Ipv4Addr, String> {
    let first = (host, 0).to_socket_addrs().map(|mut found| {
        found.find_map(|addr| match addr {
            SocketAddr::V4(addr) => Some(*addr.ip()),
            SocketAddr::V6(_) => None,
        })
    });
    match first {
        Ok(Some(addr)) => Ok(addr),
        Ok(None) => Err(format!("Can't find host {host} (no IPv4 address)")),
        Err(error) => Err(format!("Can't find host {host} ({error})")),
    }
}

fn local_ip() -> Option<Ipv4Addr> {
    let name = HOST_NAME_VARIABLES.iter().find_map(|variable| std::env::var(variable).ok())?;
    lookup(&name).ok()
}

/// Windows' `inet_addr`: 1 to 4 dotted parts, decimal, octal or hex; 255.255.255.255 is its failure value.
fn inet_addr(text: &str) -> Option<Ipv4Addr> {
    let parts = text.split('.').map(inet_part).collect::<Option<Vec<u64>>>()?;
    let (&last, head) = parts.split_last()?;
    let last_bits = 8 * (4 - u32::try_from(head.len()).ok().filter(|&count| count <= 3)?);
    if head.iter().any(|&part| part > 0xFF) || last >> last_bits != 0 {
        return None;
    }
    let addr = (head.iter().fold(0, |addr, &part| (addr << 8) | part) << last_bits) | last;
    u32::try_from(addr).ok().filter(|&addr| addr != u32::MAX).map(Ipv4Addr::from)
}

fn inet_part(part: &str) -> Option<u64> {
    let (digits, radix) = match part.as_bytes() {
        [b'0', b'x' | b'X', ..] => (&part[2..], 16),
        [b'0', _, ..] => (&part[1..], 8),
        _ => (part, 10),
    };
    if digits.starts_with('+') {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

/// Master server challenge answer: six challenge bytes through RC4 keyed with the game's secret, base64 chars.
fn gamespy_validate(challenge: &str) -> String {
    let mut data = [0u8; GAMESPY_CHALLENGE];
    for (byte, ch) in data.iter_mut().zip(challenge.chars()) {
        *byte = u32::from(ch) as u8;
    }
    let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..state.len() {
        j = j.wrapping_add(state[i]).wrapping_add(GAMESPY_KEY[i % GAMESPY_KEY.len()]);
        state.swap(i, usize::from(j));
    }
    let (mut x, mut y) = (0u8, 0u8);
    for byte in &mut data {
        x = x.wrapping_add(*byte).wrapping_add(1);
        y = y.wrapping_add(state[usize::from(x)]);
        state.swap(usize::from(x), usize::from(y));
        *byte ^= state[usize::from(state[usize::from(x)].wrapping_add(state[usize::from(y)]))];
    }
    data.chunks(3)
        .flat_map(|chunk| {
            let bits = chunk.iter().fold(0u32, |bits, &byte| (bits << 8) | u32::from(byte));
            [18, 12, 6, 0].map(|shift| char::from(crate::web::BASE64[((bits >> shift) & 63) as usize]))
        })
        .collect()
}

fn ip_arg(args: &[Value], n: usize) -> (Ipv4Addr, i32) {
    match args.get(n) {
        Some(Value::Struct(members)) => (Ipv4Addr::from(members.first().map_or(0, int).cast_unsigned()), members.get(1).map_or(0, int)),
        _ => (Ipv4Addr::UNSPECIFIED, 0),
    }
}

fn ip_value(addr: Ipv4Addr, port: i32) -> Value {
    Value::Struct(vec![Value::Int(u32::from(addr).cast_signed()), Value::Int(port)])
}

fn addr_value(at: SocketAddrV4) -> Value {
    ip_value(*at.ip(), i32::from(at.port()))
}

fn text_of(bytes: &[u8]) -> String {
    bytes.iter().take_while(|&&byte| byte != 0).map(|&byte| char::from(byte)).collect()
}

/// Text as one byte per char; a char past 255 becomes 0x7F (unverified).
fn ansi_bytes(text: &str) -> Vec<u8> {
    text.chars().map(|ch| u8::try_from(ch).unwrap_or(UNPRINTABLE)).collect()
}

fn byte_count(bytes: &[u8]) -> i32 {
    i32::try_from(bytes.len()).unwrap_or(i32::MAX)
}

/// A count of bytes kept within `byte B[255]`: retail reads and writes past it.
fn count_arg(args: &[Value], n: usize) -> usize {
    usize::try_from(int_arg(args, n)).map_or(0, |count| count.min(BYTES))
}

fn bytes_arg(args: &[Value], n: usize) -> [u8; BYTES] {
    let mut bytes = [0; BYTES];
    if let Some(Value::Array(items)) = args.get(n) {
        for (byte, item) in bytes.iter_mut().zip(items) {
            *byte = int(item) as u8;
        }
    }
    bytes
}

pub(crate) fn byte_array(bytes: &[u8]) -> Value {
    Value::Array((0..BYTES).map(|i| Value::Byte(bytes.get(i).copied().unwrap_or(0))).collect())
}

/// Bytes past those read keep what the script passed, as retail's read leaves them.
fn write_bytes(args: &mut [Value], n: usize, read: &[u8]) {
    let mut bytes = bytes_arg(args, n);
    for (byte, &value) in bytes.iter_mut().zip(read) {
        *byte = value;
    }
    set_out(args, n, byte_array(&bytes));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use p2_package::Loader;
    use p2_test_package::{PackageBuilder, PropertyType};

    use super::*;

    #[test]
    fn inet_addr_takes_short_and_based_forms_and_refuses_the_broadcast_address() {
        let local = Some(Ipv4Addr::LOCALHOST);
        assert_eq!(inet_addr("127.0.0.1"), local);
        assert_eq!(inet_addr("127.1"), local);
        assert_eq!(inet_addr("0x7f.1"), local);
        assert_eq!(inet_addr("0177.0.0.01"), local);
        assert_eq!(inet_addr("2130706433"), local);
        for bad in [BROADCAST, "1.2.3.256", "1.2.3.4.5", "localhost", "", "1..2", "+1.2.3.4", "08.1.1.1"] {
            assert_eq!(inet_addr(bad), None, "{bad}");
        }
    }

    #[test]
    fn gamespy_answers_eight_letters_from_six_challenge_bytes() {
        let answer = gamespy_validate("ABCDEF");
        assert_eq!(answer.len(), 8);
        assert!(answer.bytes().all(|byte| crate::web::BASE64.contains(&byte)));
        assert_eq!(gamespy_validate("ABCDEFGHIJ"), answer);
        assert_ne!(gamespy_validate("ABCDEG"), answer);
    }

    #[test]
    fn bytes_cross_as_latin1_cut_at_nul_and_counts_stay_in_the_array() {
        assert_eq!(text_of(b"ab\xE9\0cd"), "ab\u{E9}");
        assert_eq!(ansi_bytes("a\u{E9}\u{263A}"), [b'a', 0xE9, UNPRINTABLE]);
        assert_eq!(count_arg(&[Value::Int(400)], 0), BYTES);
        assert_eq!(count_arg(&[Value::Int(-3)], 0), 0);
    }

    fn links_vm() -> (Vm<Arc<Loader>>, [crate::ClassId; 2]) {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        let link = package.class("InternetLink", Some(actor));
        for name in ["Socket", "Port", "RemoteSocket", "DataPending"] {
            package.property(link, name, PropertyType::Int, 0);
        }
        for name in ["LinkMode", "ReceiveMode"] {
            package.property(link, name, PropertyType::Byte, 0);
        }
        let tcp = package.class("TcpLink", Some(link));
        package.property(tcp, "LinkState", PropertyType::Byte, 0);
        package.property(tcp, "AcceptClass", PropertyType::Object, 0);
        package.class("UdpLink", Some(link));
        let dir = package.write_to_temp("socket-links").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        vm.host.links.bind_to = Some(Ipv4Addr::LOCALHOST);
        let classes = ["TcpLink", "UdpLink"].map(|name| vm.find_class("Fixture", name).unwrap());
        (vm, classes)
    }

    fn manual_link(vm: &mut Vm<Arc<Loader>>, class: crate::ClassId) -> ObjectId {
        let link = vm.new_object(class, None);
        vm.construct_link(link);
        vm.store.set(link, classes::InternetLink::ReceiveMode, Value::Byte(EReceiveMode::Manual as u8));
        link
    }

    fn call(vm: &mut Vm<Arc<Loader>>, native: group::Link, link: ObjectId, args: &mut [Value]) -> Value {
        vm.link_native(native, link, args)
    }

    fn until(mut done: impl FnMut() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out");
    }

    #[test]
    fn a_tcp_link_listens_connects_sends_and_closes_on_loopback() {
        let (mut vm, [tcp, _]) = links_vm();
        let [server, client] = [(); 2].map(|()| manual_link(&mut vm, tcp));
        let Value::Int(port) = call(&mut vm, group::Link::BindPort, server, &mut [Value::Int(0), Value::Bool(false)]) else { panic!() };
        assert!(port > 0);
        assert_eq!(vm.store.read_or(server, classes::InternetLink::Port, -1), 0);
        assert_eq!(call(&mut vm, group::Link::Listen, server, &mut []), Value::Bool(true));
        assert_eq!(vm.link_state(server), Some(ELinkState::Listening));

        call(&mut vm, group::Link::BindPort, client, &mut [Value::Map, Value::Map]);
        call(&mut vm, group::Link::Open, client, &mut [ip_value(Ipv4Addr::LOCALHOST, port)]);
        assert_eq!(vm.link_state(client), Some(ELinkState::Connecting));
        until(|| {
            vm.link_tick(server).unwrap();
            vm.link_tick(client).unwrap();
            vm.link_state(client) == Some(ELinkState::Connected) && vm.store.read_or(server, classes::InternetLink::RemoteSocket, NO_SOCKET) != NO_SOCKET
        });
        assert_eq!(call(&mut vm, group::Link::IsConnected, client, &mut []), Value::Bool(true));

        vm.store.set(client, classes::InternetLink::LinkMode, Value::Byte(ELinkMode::Line as u8));
        assert_eq!(call(&mut vm, group::Link::SendText, client, &mut [Value::Str("hello".into())]), Value::Int(7));
        until(|| {
            vm.link_tick(server).unwrap();
            vm.store.read_or(server, classes::InternetLink::DataPending, 0) == 1
        });
        let mut read = [Value::Str("".into())];
        assert_eq!(call(&mut vm, group::Link::ReadText, server, &mut read), Value::Int(7));
        assert_eq!(read[0], Value::Str("hello\r\n".into()));

        assert_eq!(call(&mut vm, group::Link::Close, client, &mut []), Value::Bool(true));
        until(|| {
            vm.link_tick(client).unwrap();
            vm.link_tick(server).unwrap();
            vm.link_state(client) == Some(ELinkState::Initialized) && vm.store.read_or(server, classes::InternetLink::RemoteSocket, 0) == NO_SOCKET
        });
        assert_eq!(vm.store.read_or(client, classes::InternetLink::Socket, 0), NO_SOCKET);
        assert_eq!(vm.link_state(server), Some(ELinkState::Listening));
    }

    #[test]
    fn closing_a_link_that_never_connected_drops_its_socket() {
        let (mut vm, [tcp, _]) = links_vm();
        let link = manual_link(&mut vm, tcp);
        call(&mut vm, group::Link::BindPort, link, &mut [Value::Int(0)]);
        assert_eq!(vm.link_state(link), Some(ELinkState::Ready));
        assert_eq!(call(&mut vm, group::Link::BindPort, link, &mut [Value::Int(0)]), Value::Int(0));
        call(&mut vm, group::Link::Close, link, &mut []);
        assert_eq!(vm.link_state(link), Some(ELinkState::Initialized));
        assert_eq!(vm.store.read_or(link, classes::InternetLink::Socket, 0), NO_SOCKET);
        assert_ne!(call(&mut vm, group::Link::BindPort, link, &mut [Value::Int(0)]), Value::Int(0));
    }

    #[test]
    fn listen_empties_the_queue_and_a_listening_link_cannot_open() {
        let (mut vm, [tcp, _]) = links_vm();
        let link = manual_link(&mut vm, tcp);
        call(&mut vm, group::Link::BindPort, link, &mut [Value::Int(0)]);
        assert_eq!(call(&mut vm, group::Link::SendText, link, &mut [Value::Str("queued".into())]), Value::Int(6));
        assert_eq!(call(&mut vm, group::Link::Listen, link, &mut []), Value::Bool(true));
        assert!(vm.host.links.entries[&link].queue.is_empty());
        assert_eq!(call(&mut vm, group::Link::Open, link, &mut [ip_value(Ipv4Addr::LOCALHOST, 1)]), Value::Bool(false));
        assert_eq!(vm.link_state(link), Some(ELinkState::Listening));
        assert!(matches!(vm.host.links.entries[&link].socket, Some(Socket::Listener(_))));
    }

    #[test]
    fn a_udp_link_sends_a_datagram_its_peer_reads_with_the_sender() {
        let (mut vm, [_, udp]) = links_vm();
        let [one, two] = [(); 2].map(|()| manual_link(&mut vm, udp));
        let ports = [one, two].map(|link| match call(&mut vm, group::Link::BindPort, link, &mut [Value::Int(0)]) {
            Value::Int(port) => port,
            other => panic!("{other:?}"),
        });
        let sent = call(&mut vm, group::Link::SendText, one, &mut [ip_value(Ipv4Addr::LOCALHOST, ports[1]), Value::Str("ping".into())]);
        assert_eq!(sent, Value::Bool(true));
        until(|| {
            vm.link_tick(two).unwrap();
            vm.store.read_or(two, classes::InternetLink::DataPending, 0) == 1
        });
        let mut read = [Value::Map, Value::Map];
        assert_eq!(call(&mut vm, group::Link::ReadText, two, &mut read), Value::Int(4));
        assert_eq!(read, [ip_value(Ipv4Addr::LOCALHOST, ports[0]), Value::Str("ping".into())]);
        let mut bytes = [ip_value(Ipv4Addr::LOCALHOST, ports[1]), Value::Int(2), byte_array(&[7, 8, 9])];
        let unbound = manual_link(&mut vm, udp);
        assert_eq!(call(&mut vm, group::Link::SendBinary, unbound, &mut bytes.clone()), Value::Bool(false));
        assert_eq!(call(&mut vm, group::Link::SendBinary, one, &mut bytes), Value::Bool(false));
        let mut read = [Value::Map, Value::Int(BYTES as i32), Value::Map];
        until(|| call(&mut vm, group::Link::ReadBinary, two, &mut read) == Value::Int(2));
        assert_eq!(read[2], byte_array(&[7, 8]));
    }
}
