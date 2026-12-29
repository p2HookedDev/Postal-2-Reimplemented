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
