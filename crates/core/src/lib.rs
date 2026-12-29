//! The engine behind every Aether Share app. See `docs/ARCHITECTURE.md`.
pub mod discovery;
pub mod engine;
pub mod library;
pub mod names;
mod pair;
pub mod proto;
mod queue;
mod receive;
pub mod route;
mod send;
pub mod store;
pub mod ticket;
pub mod transfer;
pub mod update;

pub use engine::{Answer, Device, Engine, Event};
pub use iroh::{EndpointAddr, EndpointId};
pub use library::{Item, Move, Organize, Rule, What};
pub use store::{Config, Conflict, Entry, Internet, Peer};
pub use ticket::Ticket;
pub use transfer::{State, View};
pub use update::Update;
