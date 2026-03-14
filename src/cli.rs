use clap::Parser;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(clap::Subcommand, Debug)]
pub enum Commands {
    /// Ingest a repository from a URL
    Ingest { 
        /// The URL of the repository to clone
        url: String 
    },
    /// Start the REST API server
    Server { 
        /// Port to listen on
        #[arg(short, long, default_value_t = 3000)] 
        port: u16 
    },
}
