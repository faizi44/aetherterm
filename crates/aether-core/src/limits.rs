/// Every resource that terminal output can grow has a ceiling here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_cols: usize,
    pub max_rows: usize,
    /// Rows kept above the screen.
    pub scrollback_rows: usize,
    /// Byte ceiling for scrollback cell storage, whatever the row count.
    pub scrollback_bytes: usize,
    pub max_osc_bytes: usize,
    pub max_apc_bytes: usize,
    pub max_styles: usize,
    pub max_graphemes: usize,
    pub max_grapheme_bytes: usize,
    pub max_links: usize,
    pub max_link_bytes: usize,
    pub max_title_bytes: usize,
    /// Pixels in one image.
    pub max_image_pixels: usize,
    /// RGBA bytes held by all images of a session.
    pub max_image_bytes: usize,
    pub max_images: usize,
    pub max_placements: usize,
    pub max_blocks: usize,
    /// Bytes of replies (device reports and so on) waiting for the shell.
    pub max_reply_bytes: usize,
    /// Bytes of user input waiting for the shell.
    pub max_input_bytes: usize,
    pub max_clipboard_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_cols: 1000,
            max_rows: 500,
            scrollback_rows: 10_000,
            scrollback_bytes: 16 << 20,
            max_osc_bytes: 256 << 10,
            max_apc_bytes: 64 << 10,
            max_styles: 65_535,
            max_graphemes: 8_192,
            max_grapheme_bytes: 64,
            max_links: 2_048,
            max_link_bytes: 2_083,
            max_title_bytes: 512,
            max_image_pixels: 16 << 20,
            max_image_bytes: 64 << 20,
            max_images: 64,
            max_placements: 256,
            max_blocks: 1_000,
            max_reply_bytes: 64 << 10,
            max_input_bytes: 16 << 20,
            max_clipboard_bytes: 1 << 20,
        }
    }
}
