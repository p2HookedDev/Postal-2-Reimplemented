use crate::{Callee, Expr};

#[test]
fn finds_nested_object_consts() {
    let spawn = Expr::Call { callee: Callee::Native(0), args: vec![Expr::ObjectConst(7), Expr::Nothing] };
    let tree = Expr::JumpIfNot { target: 0, condition: Box::new(Expr::Linked { link: 0, expr: Box::new(spawn) }) };
    let mut found = Vec::new();
    tree.visit(&mut |e| {
        if let Expr::ObjectConst(r) = e {
            found.push(*r);
        }
    });
    assert_eq!(found, [7]);
}
