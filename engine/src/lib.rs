//! Mailroom's engine. No window, none of Olo's kit and nothing of Gmail's
//! in here: what a message is, the copy of them on this computer, how that
//! is kept in step with a provider, how mail is sorted and found, and how
//! a message is read. `docs/DESIGN.md` says why each part is as it is.

pub mod account;
pub mod answer;
pub mod clean;
pub mod clock;
pub mod compose;
pub mod datebook;
pub mod doubt;
pub mod fill;
pub mod filter;
pub mod guard;
pub mod invite;
pub mod labels;
pub mod later;
pub mod list;
pub mod mail;
pub mod model;
pub mod ours;
pub mod own;
pub mod post;
pub mod provider;
pub mod queue;
pub mod search;
pub mod sort;
pub mod standin;
pub mod store;
pub mod strangers;
pub mod sync;

pub use model::{Address, Group, Place, Rgb, Role};
pub use own::Own;
pub use provider::{Fault, Provider};
pub use store::{Store, Trouble};
