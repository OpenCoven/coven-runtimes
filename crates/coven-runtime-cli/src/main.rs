//! conjure — author, validate, conformance-test, and package Coven runtime adapters.

mod commands;
mod datetime;
mod sha256;
mod studio;
mod template;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "conjure",
    version,
    about = "Author and validate Coven runtime adapters",
    long_about = "conjure is the authoring toolkit for the Coven runtime SDK.\n\
                  Scaffold a new adapter, validate a manifest against the shared \
                  spec, run conformance checks against the runtime binary, and \
                  package a manifest for publishing to a registry."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scaffold a new adapter manifest from a template.
    New(commands::new::NewArgs),
    /// Author a manifest interactively: live validation, launch preview, and probing (TUI).
    Studio(commands::studio::StudioArgs),
    /// Validate an adapter manifest against the shared spec rules.
    Validate(commands::validate::ValidateArgs),
    /// Run conformance checks: probe the runtime binary for its declared capabilities.
    Test(commands::test::TestArgs),
    /// Generate or verify read-only Psyche rehearsal transcripts offline.
    Rehearsal(commands::rehearsal::Args),
    /// Package a validated manifest for publishing (canonical JSON + checksum).
    Package(commands::package::PackageArgs),
    /// Maintain the canonical registry of accepted runtimes (build/check/add/list/yank).
    Registry(commands::registry::RegistryArgs),
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::New(args) => commands::new::run(args),
        Command::Studio(args) => commands::studio::run(args),
        Command::Validate(args) => commands::validate::run(args),
        Command::Test(args) => commands::test::run(args),
        Command::Rehearsal(args) => commands::rehearsal::run(args),
        Command::Package(args) => commands::package::run(args),
        Command::Registry(args) => commands::registry::run(args),
    }
}
