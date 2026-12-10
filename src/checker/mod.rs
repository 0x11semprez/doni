//! Static checks run after parsing and before execution.

mod meta;
mod realtime;

pub use meta::check_meta;
pub use realtime::check_realtime;
