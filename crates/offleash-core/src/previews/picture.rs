/// To draw as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Such as `png`, in small letters.
    pub format: String,
    pub content: Vec<u8>,
}

pub fn read(path: &str, content: Vec<u8>) -> Option<Picture> {
    let (_, ending) = path.rsplit_once('.')?;
    Some(Picture {
        format: ending.to_ascii_lowercase(),
        content,
    })
}
