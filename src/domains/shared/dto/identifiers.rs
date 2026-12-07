use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);
    };
}
identifier!(JobId);
identifier!(DeviceId);
identifier!(ProcessHandle);
identifier!(CorrelationId);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OutputCursor(String);

impl TryFrom<String> for OutputCursor {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty() || value.chars().count() > 512 || value.chars().any(char::is_control) {
            return Err("invalid output cursor");
        }
        Ok(Self(value))
    }
}

impl From<OutputCursor> for String {
    fn from(cursor: OutputCursor) -> Self {
        cursor.0
    }
}
