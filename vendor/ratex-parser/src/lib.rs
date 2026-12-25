pub mod environments;
pub mod error;
pub(crate) mod expansion_budget;
pub mod functions;
pub mod macro_expander;
pub mod parse_node;
pub mod parser;
pub(crate) mod stack_safety;
pub mod unicode_sup_sub;

/// matterless: a debug build can switch off the limits marked `matterless:` with this, to test what holds the parser when they fail.
pub static NO_LIMITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn limit(n: usize) -> usize {
    if cfg!(debug_assertions) && NO_LIMITS.load(std::sync::atomic::Ordering::Relaxed) { usize::MAX } else { n }
}

pub use error::{ParseError, ParseResult};
pub use parse_node::{Mode, ParseNode};
pub use parser::{parse, Parser};
