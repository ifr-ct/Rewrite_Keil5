pub mod backend;
pub mod error;
pub mod model;
pub mod state;

pub use backend::*;
pub use error::*;
pub use model::*;
pub use state::*;

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
