//! `voxide-server`: a world that others join (docs/PC-ONLINE.md).

use std::path::PathBuf;
use std::time::Duration;
use voxide_host::online::{self, Serve};
use voxide_host::{net, worlds, Config};

const HELP: &str = "voxide-server - host a VoXide Deluxe world for others to join

USAGE: voxide-server [OPTIONS]
  --world NAME        the world to play, up to 8 letters (SERVER). Made if there is none
  --worlds DIR        the folder of worlds (server-worlds, beside the game's own)
  --port N            the port to open (24640)
  --players N         how many may play at once, 1 to 8 (8)
  --password TEXT     what players have to type
  --open              no password: whoever finds the server can play
  --owner NAME        who gets the character of a world that was played alone
  --distance N        how far the world is loaded around each player, 8 to 64 (32)
  --save-every MIN    minutes between two saves (5)
  --seed N --flat --sky --classic    for a new world

Without --password or --open the server makes up a password and shows it.
Ctrl-C saves the world and stops.";

fn stop(why: &str) -> ! {
    eprintln!("{why}\n\n{HELP}");
    std::process::exit(2);
}

fn number<T: std::str::FromStr + PartialOrd>(what: &str, v: &str, from: T, to: T) -> T {
    match v.parse::<T>() {
        Ok(n) if n >= from && n <= to => n,
        _ => stop(&format!("{what}: {v} will not do")),
    }
}

pub fn run(args: &[String]) {
    let mut cfg = Config { headless: true, skip_intro: true, view: Some(-1), players: 2, ..Config::default() };
    let mut serve = Serve {
        port: net::PORT,
        most: net::SEATS,
        password: None,
        distance: 32,
        every: Duration::from_secs(300),
        dir: voxide_host::default_card_path().with_file_name("server-worlds"),
        slot: 0,
        name: "SERVER".into(),
        owner: "OWNER".into(),
        speed: 1,
    };
    let (mut open, mut seed, mut flat, mut sky, mut classic) = (false, None, false, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (key, given) = match a.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (a.as_str(), None),
        };
        let mut value = || given.clone().or_else(|| it.next().cloned()).unwrap_or_else(|| stop(&format!("{key} needs a value")));
        match key {
            "--world" => serve.name = value(),
            "--worlds" => serve.dir = PathBuf::from(value()),
            "--port" => serve.port = number(key, &value(), 1, 65535),
            "--players" => serve.most = number(key, &value(), 1, net::SEATS),
            "--password" => serve.password = Some(value()),
            "--open" => open = true,
            "--owner" => serve.owner = value(),
            "--distance" => serve.distance = number(key, &value(), 8, 64),
            "--save-every" => serve.every = Duration::from_secs(60 * number(key, &value(), 1, 1440)),
            // For tests.
            "--speed" => serve.speed = number(key, &value(), 1, 50),
            "--seed" => seed = Some(number(key, &value(), i32::MIN, i32::MAX)),
            "--flat" => flat = true,
            "--sky" => sky = true,
            "--classic" => classic = true,
            "--assets" => cfg.assets_dir = Some(PathBuf::from(value())),
            "--help" | "-h" => {
                println!("{HELP}");
                return;
            }
            _ => stop(&format!("{key}: no such option")),
        }
    }
    for (what, name) in [("--world", &mut serve.name), ("--owner", &mut serve.owner)] {
        match net::name_of(name) {
            Some(n) => *name = String::from_utf8_lossy(&n).trim_end().into(),
            None => stop(&format!("{what}: 1 to 8 letters")),
        }
    }
    if open && serve.password.is_some() {
        stop("--open and --password: one or the other");
    }
    if serve.password.as_deref() == Some("") {
        stop("--password: it is empty. For a server without one, say --open");
    }
    if !open && serve.password.is_none() {
        serve.password = Some(net::new_password());
    }
    match worlds::named(&serve.dir, &serve.name) {
        Some(slot) => {
            serve.slot = slot;
            cfg.load_slot = Some(slot);
        }
        None => {
            serve.slot = (0..99).find(|&s| !worlds::exists(&serve.dir, s)).unwrap_or_else(|| stop("the folder of worlds is full"));
            cfg.new_world = Some((seed.unwrap_or_else(net::random_seed), flat, sky, !classic));
        }
    }
    println!("voxide-server {}", env!("CARGO_PKG_VERSION"));
    println!("world     {} in {}", serve.name, serve.dir.display());
    println!("port      {}", serve.port);
    println!("players   {}", serve.most);
    match &serve.password {
        Some(p) => println!("password  {p}"),
        None => println!("password  none: whoever finds this server can play"),
    }
    // Nothing of this computer's player: a card of its own that is never saved.
    cfg.card_path = std::env::temp_dir().join(format!("voxide-server-{}.mcd", std::process::id()));
    cfg.worlds_dir = Some(serve.dir.clone());
    cfg.serve = Some(serve);
    std::env::set_var("SDL_VIDEODRIVER", "dummy");
    std::env::set_var("SDL_AUDIODRIVER", "dummy");
    online::catch_stop();
    voxide_host::init(cfg);
    voxide_game::main();
}
