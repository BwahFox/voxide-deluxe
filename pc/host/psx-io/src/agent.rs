//! Structured agent observation/action hooks.

pub use voxide_agent::{Snapshot, View};

pub fn set_ready() {
    voxide_host::agent_set_ready();
}

pub fn publish(snap: &Snapshot) {
    voxide_host::agent_publish(snap);
}

pub fn set_item_name(id: u8, name: &str) {
    voxide_host::agent_set_item_name(id, name);
}

/// Is an agent connected? The view is not worth filling otherwise.
pub fn active() -> bool {
    voxide_host::agent_active()
}

pub fn publish_view(view: &View) {
    voxide_host::agent_publish_view(view);
}

pub fn set_cell_name(cell: u8, name: &str, state: u8) {
    voxide_host::agent_set_cell_name(cell, name, state);
}

pub fn set_sign(cell: u8, lines: &[&str]) {
    voxide_host::agent_set_sign(cell, lines);
}
