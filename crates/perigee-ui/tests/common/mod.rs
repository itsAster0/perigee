use std::sync::Arc;

use perigee_types::schema::ComponentTable;
use perigee_types::{ComponentId, NodeId, OwnerId};
use perigee_ui::{Tree, Txn, UiLimits};

pub const MOUNT: OwnerId = OwnerId(0);

pub fn tree() -> Tree {
    limited(UiLimits {
        nodes: 1_000,
        depth: 30,
    })
}

pub fn limited(limits: UiLimits) -> Tree {
    let components = perigee_builtins::components::components();
    let table = ComponentTable::new(components).expect("unique names");
    Tree::new(Arc::new(table), limits)
}

pub fn kind(name: &str) -> ComponentId {
    let components = perigee_builtins::components::components();
    let table = ComponentTable::new(components).expect("unique names");
    table.find(name).expect("a built-in component").0
}

pub fn view(txn: &mut Txn<'_>, owner: OwnerId) -> NodeId {
    txn.create(owner, kind("@perigee/view")).expect("a view")
}
