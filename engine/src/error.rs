//! The ways one panorama can fail. A kind is a name the window turns into a sentence in the user's language;
//! the detail is the raw reason, shown beside it and copyable.

use crate::ids::{InputError, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrKind {
    /// The line is not an ID or a link with one.
    NotAnId,
    /// A shortened link.
    ShortLink,
    /// An ID of a kind that cannot be downloaded (yet).
    Unsupported,
    /// The service answers too often asked: a rate limit or a captcha page.
    TooManyRequests,
    /// The service answered with an error status.
    BadStatus,
    /// The answer could not be read.
    Parse,
    /// No panorama has this ID.
    NoImage,
    /// The network failed.
    Network,
    /// A tile could not be fetched or read.
    Tiles,
    /// The picture could not be written in the chosen format.
    Encode,
    /// The town the picture was taken in could not be looked up (a destination with a sub-folder per city).
    City,
    /// The file could not be saved.
    Save,
    /// A file of that name is already there.
    Exists,
    /// The pattern gives the same name to several panoramas.
    PatternNotUnique,
    /// The user stopped the download.
    Aborted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanoError {
    pub kind: ErrKind,
    pub detail: String,
}

impl PanoError {
    pub fn new(kind: ErrKind, detail: impl Into<String>) -> Self {
        Self { kind, detail: detail.into() }
    }

    pub fn aborted() -> Self {
        Self::new(ErrKind::Aborted, "")
    }
}

impl From<InputError> for PanoError {
    fn from(e: InputError) -> Self {
        let kind = match e {
            InputError::ShortLink => ErrKind::ShortLink,
            InputError::NoIdInLink | InputError::NotAnId => ErrKind::NotAnId,
        };
        Self::new(kind, "")
    }
}

/// The error for an ID of a kind this version cannot download.
pub fn unsupported(kind: Kind) -> PanoError {
    let what = match kind {
        Kind::Legacy => "an old ID format that is no longer served",
        Kind::UserAdded => "a photo sphere uploaded by a user",
        Kind::Reference => "an uploaded picture, which is added from the Search view (its address comes with the search)",
        Kind::Classic => "a street-level panorama",
    };
    PanoError::new(ErrKind::Unsupported, what)
}
