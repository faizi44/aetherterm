#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Allow,
    Ask,
    Deny,
}

/// What programs running in the terminal may request with escape sequences.
///
/// Some requests have no setting because they are never honoured: reporting the
/// window title or any other attacker-controlled text back as input, moving or
/// resizing the window, and reading images from local files by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    /// OSC 52 writes.
    pub clipboard_write: Permission,
    /// OSC 52 reads, which hand clipboard contents to the program.
    pub clipboard_read: Permission,
    pub set_title: bool,
    pub hyperlinks: bool,
    pub images: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            clipboard_write: Permission::Ask,
            clipboard_read: Permission::Deny,
            set_title: true,
            hyperlinks: true,
            images: true,
        }
    }
}
