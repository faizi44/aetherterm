use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb,
    #[default]
    Rgba,
    Png,
}

/// Where the pixel data comes from. Only `Direct` stays inside the terminal
/// stream; the others make the terminal open a local object by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Medium {
    #[default]
    Direct,
    File,
    TempFile,
    SharedMemory,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compression {
    #[default]
    None,
    Zlib,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsError {
    Malformed,
}

/// A Kitty graphics protocol command (`APC G ... ST`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphicsCommand {
    pub action: u8,
    pub format: PixelFormat,
    pub medium: Medium,
    pub compression: Compression,
    pub more: bool,
    pub quiet: u8,
    pub id: u32,
    pub number: u32,
    pub placement: u32,
    pub width: u32,
    pub height: u32,
    /// Source rectangle: x, y, width, height. Zero size means the whole image.
    pub crop: [u32; 4],
    pub cols: u32,
    pub rows: u32,
    pub z: i32,
    pub keep_cursor: bool,
    pub delete: u8,
    pub payload: Vec<u8>,
}

impl GraphicsCommand {
    /// Parses the APC body after the leading `G`.
    pub fn parse(data: &[u8]) -> Result<Self, GraphicsError> {
        let split = data.iter().position(|b| *b == b';').unwrap_or(data.len());
        let control = std::str::from_utf8(&data[..split]).map_err(|_| GraphicsError::Malformed)?;
        let mut cmd = Self {
            action: b't',
            format: PixelFormat::Rgba,
            medium: Medium::Direct,
            compression: Compression::None,
            more: false,
            quiet: 0,
            id: 0,
            number: 0,
            placement: 0,
            width: 0,
            height: 0,
            crop: [0; 4],
            cols: 0,
            rows: 0,
            z: 0,
            keep_cursor: false,
            delete: b'a',
            payload: Vec::new(),
        };
        for pair in control.split(',').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').ok_or(GraphicsError::Malformed)?;
            let num = || value.parse::<u32>().map_err(|_| GraphicsError::Malformed);
            let letter = || match value.as_bytes() {
                [b] => Ok(*b),
                _ => Err(GraphicsError::Malformed),
            };
            match key {
                "a" => cmd.action = letter()?,
                "f" => {
                    cmd.format = match num()? {
                        24 => PixelFormat::Rgb,
                        32 => PixelFormat::Rgba,
                        100 => PixelFormat::Png,
                        _ => return Err(GraphicsError::Malformed),
                    }
                }
                "t" => {
                    cmd.medium = match letter()? {
                        b'd' => Medium::Direct,
                        b'f' => Medium::File,
                        b't' => Medium::TempFile,
                        b's' => Medium::SharedMemory,
                        _ => return Err(GraphicsError::Malformed),
                    }
                }
                "o" => {
                    cmd.compression = match letter()? {
                        b'z' => Compression::Zlib,
                        _ => return Err(GraphicsError::Malformed),
                    }
                }
                "m" => cmd.more = num()? == 1,
                "q" => cmd.quiet = num()?.min(2) as u8,
                "i" => cmd.id = num()?,
                "I" => cmd.number = num()?,
                "p" => cmd.placement = num()?,
                "s" => cmd.width = num()?,
                "v" => cmd.height = num()?,
                "x" => cmd.crop[0] = num()?,
                "y" => cmd.crop[1] = num()?,
                "w" => cmd.crop[2] = num()?,
                "h" => cmd.crop[3] = num()?,
                "c" => cmd.cols = num()?,
                "r" => cmd.rows = num()?,
                "z" => cmd.z = value.parse().map_err(|_| GraphicsError::Malformed)?,
                "C" => cmd.keep_cursor = num()? == 1,
                "d" => cmd.delete = letter()?,
                _ => {}
            }
        }
        if let Some(payload) = data.get(split + 1..) {
            cmd.payload = BASE64.decode(payload).map_err(|_| GraphicsError::Malformed)?;
        }
        Ok(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let c = GraphicsCommand::parse(b"a=T,f=24,s=1,v=2,i=7,z=-3,m=1;AAAA").unwrap();
        assert_eq!((c.action, c.format, c.id, c.z, c.more), (b'T', PixelFormat::Rgb, 7, -3, true));
        assert_eq!(c.payload, [0, 0, 0]);
        assert_eq!(GraphicsCommand::parse(b"t=f;L2V0Yw").unwrap().medium, Medium::File);
        for bad in [&b"f=1"[..], b"s=-1", b"a", b"a=TT", b";###", b"s=99999999999"] {
            assert_eq!(GraphicsCommand::parse(bad), Err(GraphicsError::Malformed));
        }
    }
}
