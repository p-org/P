#![forbid(unsafe_code)]
//! Directive-driven (`//@` / `//~`) UI, runtime, and cross-engine differential test harness
//! for P 4.0.

pub mod diff_observe;
pub mod diff_rust;
pub mod directives;
pub mod generator;
pub mod machine_generator;
pub mod property_generator;
pub mod runner;
