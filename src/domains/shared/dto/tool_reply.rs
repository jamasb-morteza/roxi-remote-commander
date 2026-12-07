use super::contract_error::ContractError;
use serde::{Serialize, Serializer, ser::SerializeStruct};

/// The Roxi application payload. JSON-RPC/MCP transport errors are handled by the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolReply<T> {
    Success(T),
    Failure(ContractError),
}

impl<T: Serialize> Serialize for ToolReply<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut reply = serializer.serialize_struct("ToolReply", 2)?;
        match self {
            Self::Success(data) => {
                reply.serialize_field("ok", &true)?;
                reply.serialize_field("data", data)?;
            }
            Self::Failure(error) => {
                reply.serialize_field("ok", &false)?;
                reply.serialize_field("error", error)?;
            }
        }
        reply.end()
    }
}
