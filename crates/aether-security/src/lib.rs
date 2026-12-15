//! Security decisions, kept free of UI and terminal state so they can be
//! tested on their own. Everything a program prints is treated as untrusted.

mod command;
mod paste;
mod policy;
mod redact;
mod text;
mod url;

pub use command::{CommandError, CommandReview, review_command};
pub use paste::{PasteReview, encode_paste, review_paste};
pub use policy::{Permission, Policy};
pub use redact::redact;
pub use text::clean_text;
pub use url::{UrlError, UrlReview, review_url};
