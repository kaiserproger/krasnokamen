//! Native vegetation rules. The tick host owns world writes and entity births.

pub mod chorus;
pub mod neighbors;
pub mod properties;
pub mod roll;
pub mod rules;

#[cfg(test)]
mod plants_tests;
