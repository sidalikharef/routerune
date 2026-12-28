use routerune_windows_adapter::{
    blocked_json, capability_json, validate, PlanInput, MAX_CONFIG_BYTES,
};
use std::fs::File;
use std::io::Read;
use std::net::IpAddr;

fn err(code: &str) -> ! {
    println!(
        r#"{{"status":"invalid_input","reason":"{}","changed":false}}"#,
        code
    );
    std::process::exit(1)
}

fn read_source(path: &str) -> String {
    let metadata = std::fs::symlink_metadata(path).unwrap_or_else(|_| err("source_unavailable"));
    if !metadata.file_type().is_file() || metadata.len() > MAX_CONFIG_BYTES as u64 {
        err("invalid_config_source");
    }
    let file = File::open(path).unwrap_or_else(|_| err("source_unavailable"));
    let mut text = String::new();
    file.take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .unwrap_or_else(|_| err("invalid_config_source"));
    if text.len() > MAX_CONFIG_BYTES {
        err("invalid_config_source");
    }
    text
}

fn main() {
    let mut args = std::env::args_os().skip(1).map(|arg| {
        arg.into_string()
            .unwrap_or_else(|_| err("invalid_argument_encoding"))
    });
    let Some(command) = args.next() else {
        println!("RouteRune Windows adapter: status | plan | apply | disconnect\nSee README.md. Only read-only planning/simulation; live operations disabled.");
        return;
    };
    match command.as_str() {
        "--help" | "help" => {
            println!("plan --name rr-0123abcd --wireguard-exe PATH --config-path PATH --source LOCAL_FILE --allow PRIVATE_IP [--allow PRIVATE_IP ...]\nstatus | apply [--consent] | disconnect [--consent]\nLive mutations always disabled; previews do not verify the host.");
        }
        "status" => {
            if args.next().is_some() {
                err("unexpected_argument");
            }
            println!("{}", capability_json());
        }
        "apply" | "disconnect" => {
            // No code path reaches an OS command. Consent is shown for callers,
            // but does not unlock an untested backend.
            let args: Vec<_> = args.collect();
            if !args.is_empty() && args != ["--consent"] {
                err("unexpected_argument");
            }
            println!("{}", blocked_json(!args.is_empty()));
            std::process::exit(2);
        }
        "plan" => {
            let mut name = None;
            let mut exe = None;
            let mut config = None;
            let mut source = None;
            let mut destinations = Vec::<IpAddr>::new();
            while let Some(arg) = args.next() {
                let value = args.next().unwrap_or_else(|| err("missing_argument_value"));
                match arg.as_str() {
                    "--name" if name.is_none() => name = Some(value),
                    "--wireguard-exe" if exe.is_none() => exe = Some(value),
                    "--config-path" if config.is_none() => config = Some(value),
                    "--source" if source.is_none() => source = Some(value),
                    "--allow" => destinations
                        .push(value.parse().unwrap_or_else(|_| err("invalid_approved_ip"))),
                    _ => err("unknown_or_duplicate_argument"),
                }
            }
            let name = name.unwrap_or_else(|| err("missing_name"));
            let exe = exe.unwrap_or_else(|| err("missing_executable"));
            let config = config.unwrap_or_else(|| err("missing_config_path"));
            let source = source.unwrap_or_else(|| err("missing_source"));
            let text = read_source(&source);
            match validate(PlanInput {
                tunnel_name: &name,
                executable: &exe,
                config_path: &config,
                config_text: &text,
                approved_destinations: &destinations,
            }) {
                Ok(plan) => println!("{}", plan.to_json()),
                Err(code) => err(code.code()),
            }
        }
        _ => err("unknown_command"),
    }
}
