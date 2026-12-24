use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// The server no longer accepts our token.
    SignInAgain,
    Offline,
    /// The server answered, but can't help right now.
    Busy(u16),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// True when trying again later is likely to work.
    pub fn passes(&self) -> bool {
        matches!(self, Error::Offline | Error::Busy(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::SignInAgain => write!(f, "The server wants you to sign in again. Add the network once more to renew it."),
            Error::Offline => write!(f, "Can't reach the server. Check your internet connection."),
            Error::Busy(status) => write!(f, "The server has a problem right now (error {status}). Try again later."),
            Error::Other(text) => write!(f, "{text}"),
        }
    }
}

pub fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::Other(text.into()))
}

/// Adds what we were doing to a library error.
pub trait Context<T> {
    fn context(self, what: &str) -> Result<T>;
}

impl<T, E: fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, what: &str) -> Result<T> {
        self.map_err(|e| Error::Other(format!("{what}: {e}")))
    }
}
