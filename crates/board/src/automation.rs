//! Automation rules, catalog, execution and history.
mod engine;
mod model;
mod rules;
mod store;

pub use engine::{
    ButtonError, Error as EngineError, Event, apply, apply_conversation_post, press_button,
};
pub use model::*;
pub use store::{
    HISTORY_PAGE, RULE_PAGE, StoreError, catalog, history, list, parse_rule_id, resolve, rule_id,
    save, set_archived, set_enabled,
};

pub(crate) use store::disable_dependencies;
