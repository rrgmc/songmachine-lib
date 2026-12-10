//! MIDI port listing, matching, opening, reconnection tracking, and Active Sensing liveness.

pub mod link;
pub mod liveness;
pub mod ports;

pub use link::{Link, LinkAction};
pub use liveness::{ACTIVE_SENSING, Presence, SENSING_TIMEOUT, Verdict, Watch};
pub use ports::{
    device_ports, find_port, is_software_port, list_inputs, list_outputs, next_choice, open_input,
    open_output, short_name, unique_names,
};
