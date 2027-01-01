//! A small stock exchange: a correct matching engine, then a fast one.

pub mod accounts;
pub mod book;
pub mod generator;
mod id_hash;
mod ids;
pub mod market;
pub mod reader;
pub mod types;
mod waiting;
