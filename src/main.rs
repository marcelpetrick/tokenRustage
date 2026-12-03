// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::process::ExitCode;

use clap::Parser;
use tokenrustage::app::{Args, run};

fn main() -> ExitCode {
    let env = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    match run(Args::parse(), env) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "tokenusage2: {}",
                tokenrustage::render::clean(&format!("{error:#}"))
            );
            ExitCode::from(2)
        }
    }
}
