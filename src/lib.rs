//! Read NWD containers, model hierarchies, fragment placements and paged geometry.
use std::io::{self, ErrorKind};
pub type Result<T> = io::Result<T>;
pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}
macro_rules! check {
    ($condition:expr, $message:expr) => {
        if !($condition) {
            return Err(crate::invalid($message));
        }
    };
}
pub mod assembly;
mod binary;
mod cipher;
mod container;
pub mod export;
mod geometry;
mod metadata;
mod products;
pub use products::{Camera, ExternalReferences, PathRemap, ViewFields, Viewpoint};
mod scene;
pub use container::{Chunk, Document, Limits};
pub use geometry::{Attribute, Compression, Geometry, Primitive};
pub use metadata::{Graph, Metadata, Object, ObjectRef, PathNode, Property, Value};
pub use scene::{Appearance, Asset, AssetFile, GeometryRef, Instance, Model, Placement};
