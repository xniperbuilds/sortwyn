//! Sortwyn organizer: decides where files belong, moves them safely as the user, records every
//! move in a journal, and can undo any move, batch or day.
pub mod auto;
pub mod classify;
pub mod deep;
pub mod drive;
pub mod dupes;
pub mod folders;
pub mod views;
pub mod journal;
pub mod layout;
pub mod leave;
pub mod mover;
pub mod plan;
pub mod protect;
pub mod space;
