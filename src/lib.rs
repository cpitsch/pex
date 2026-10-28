pub mod execution;
pub mod extract;
#[cfg(test)]
mod fixtures;
pub mod variant;

pub use execution::ProcessExecution;
pub use extract::{extract_by_connected_components, extract_by_flattening, extract_by_leading_type};
pub use variant::{EventLabel, Variant, compute_variants};
