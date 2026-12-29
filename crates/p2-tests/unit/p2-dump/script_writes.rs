use p2_test_package::token::Token;
use p2_test_package::{PackageBuilder, Script};

use super::*;

#[test]
fn only_assigned_properties_count_as_written_with_their_function() {
    let mut builder = PackageBuilder::new("Fixture");
    let class = builder.class("Spawner", None);
    let rate = builder.int_property(class, "SpawnRate", 0);
    let read = builder.int_property(class, "OnlyRead", 0);
    let function = builder.function(class, "Run", 0);
    builder.script(
        function,
        Script::new()
            .token(Token::Let)
            .token(Token::InstanceVariable)
            .object(rate)
            .token(Token::InstanceVariable)
            .object(read),
    );
    let bytes = builder.bytes();
    let package = Package::parse(&bytes).unwrap();
    let mut found = Vec::new();
    script_writes(&package, &bytes, &mut found);
    assert_eq!(found, vec![("spawner".to_owned(), "spawnrate".to_owned(), "Spawner.Run".to_owned())]);
}
