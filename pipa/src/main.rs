use clap::Parser; // CLI argument parsing
use std::process::ExitCode;

mod cli; // Local CLI definitions (structs/enums)
mod commands; // Local command implementations

use cli::{Cli, Commands, ContractCommands, LogsCommands, ProfileCommands};

#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    dotenv::dotenv().ok(); // Load environment variables from .env
    let cli = Cli::parse(); // Parse CLI args into `Cli` struct

    match cli.command {
        Some(Commands::Run { contract, all }) => {
            if all && contract.is_some() {
                eprintln!("❌ Cannot specify both contract name and --all");
                std::process::exit(1);
            }
            if !all && contract.is_none() {
                eprintln!("❌ Must specify either contract name or --all");
                std::process::exit(1);
            }

            let succeeded = if all {
                commands::run::run_all().await
            } else if let Some(name) = contract {
                commands::run::run_single(&name).await
            } else {
                unreachable!("run arguments were validated above")
            };
            return Ok(if succeeded {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        Some(Commands::Contract { contract_command }) => match contract_command {
            ContractCommands::List => commands::contract::list().await,
            ContractCommands::Validate { file } => commands::contract::validate(&file).await,
            ContractCommands::Show { name } => commands::contract::show(&name).await,
            ContractCommands::Schema => commands::contract::schema(),
        },
        Some(Commands::Profile { profile_command }) => match profile_command {
            ProfileCommands::List => commands::profile::list().await,
            ProfileCommands::Test { profile } => commands::profile::test(&profile).await,
        },
        Some(Commands::Health) => commands::health::run().await,

        Some(Commands::Logs { logs_command }) => match logs_command {
            LogsCommands::Verify { date, all, vkeys, anchor } => {
                commands::logs::verify(date.as_deref(), all, vkeys, anchor).await;
            }
            LogsCommands::Migrate => commands::logs::migrate(),
            LogsCommands::Vkey => commands::logs::vkey(),
        },
        Some(Commands::Init) => commands::init::init_project(),
        None => {
            println!("No command specified. Use --help for usage information.");
        }
    }

    Ok(ExitCode::SUCCESS)
}
