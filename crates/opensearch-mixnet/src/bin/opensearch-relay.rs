//! Runs a relay, and makes the signed list of relays.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use data_encoding::{BASE64, HEXLOWER};
use opensearch_mixnet::{Directory, ExitPolicy, Publisher, Relay, RelayKey, Signed};

const HELP: &str = "opensearch-relay new-key KEYFILE
    Makes a key for a relay and prints its public part, for the list.
opensearch-relay run KEYFILE LISTEN DIRECTORY PUBLISHER [--exit]
    Runs a relay at LISTEN, such as 0.0.0.0:4460. DIRECTORY is the signed list, read again
    every minute, and PUBLISHER the public key of whoever signs it. With --exit it also
    connects to websites, on ports 80 and 443, which then see this computer's address.
opensearch-relay new-publisher KEYFILE
    Makes a key for signing lists and prints its public part, for users and relays.
opensearch-relay sign KEYFILE LIST DAYS
    Signs LIST, a JSON file with \"name\" and \"relays\" (each with \"name\", \"operator\",
    \"address\", \"key\" and \"exit\"), for so many days, and prints the result.";

type Failure = Box<dyn std::error::Error>;

fn new_seed(path: &str) -> Result<[u8; 32], Failure> {
    let seed = RelayKey::new_seed();
    let mut options = std::fs::OpenOptions::new();
    // Never over a key that is in use.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    writeln!(options.open(path)?, "{}", HEXLOWER.encode(&seed))?;
    Ok(seed)
}

fn seed(path: &str) -> Result<[u8; 32], Failure> {
    let text = std::fs::read_to_string(path)?;
    Ok(HEXLOWER.decode(text.trim().as_bytes())?.try_into().map_err(|_| "the key file is damaged")?)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn directory(path: impl AsRef<Path>, publisher: &str) -> Result<Directory, Failure> {
    Ok(Signed::read(&std::fs::read_to_string(path)?)?.check(publisher, now())?)
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["new-key", file] => println!("{}", BASE64.encode(RelayKey::from_seed(new_seed(file)?).public())),
        ["new-publisher", file] => println!("{}", Publisher::from_seed(new_seed(file)?).public()),
        ["sign", key, list, days] => {
            let mut list: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(list)?)?;
            list["expires"] = (now() + days.parse::<u64>()? * 86_400).into();
            let publisher = Publisher::from_seed(seed(key)?);
            let signed = publisher.sign(&serde_json::from_value(list)?);
            // Better now than when users get it.
            signed.check(&publisher.public(), now())?;
            println!("{}", serde_json::to_string(&signed)?);
        }
        ["run", key, listen, list, publisher, ref rest @ ..] if matches!(rest, [] | ["--exit"]) => {
            let exit = (!rest.is_empty()).then(ExitPolicy::default);
            let listener = tokio::net::TcpListener::bind(listen).await?;
            let relay = Relay::start(listener, RelayKey::from_seed(seed(key)?), directory(list, publisher)?, exit).await?;
            eprintln!("The relay listens at {}.", relay.address);
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                match directory(list, publisher) {
                    Ok(directory) => relay.use_directory(directory),
                    Err(e) => eprintln!("The list of relays was not read again: {e}."),
                }
            }
        }
        _ => {
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    }
    Ok(())
}
