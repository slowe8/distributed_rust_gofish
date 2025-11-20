use anyhow::{anyhow, Result};
use clap::Parser;
use distributed_rust_gofish::protocol::*;
use std::net::UdpSocket;

#[derive(Parser, Debug)]
struct Args {
    /// UDP port to listen on
    port: u16,
}

struct Manager {
    players: Vec<PlayerInfo>,
    games: Vec<GameInfo>,
}

impl Manager {
    fn new() -> Self {
        Self {
            players: Vec::new(),
            games: Vec::new(),
        }
    }

    fn find_player(&self, name: &str) -> Option<&PlayerInfo> {
        self.players.iter().find(|p| p.name == name)
    }

    fn find_player_mut(&mut self, name: &str) -> Option<&mut PlayerInfo> {
        self.players.iter_mut().find(|p| p.name == name)
    }

    fn handle_register(&mut self, buf: &[u8]) -> Result<PlayerInfo> {
        if buf.len() < 4 + PLAYER_WIRE_SIZE {
            return Err(anyhow!("register packet too short"));
        }
        let (player, _) = PlayerInfo::from_wire(&buf[4..])?;
        if self.players.len() >= MAX_PLAYERS {
            return Err(anyhow!("player limit reached"));
        }
        if self.find_player(&player.name).is_some() {
            return Err(anyhow!("player already registered"));
        }
        self.players.push(player.clone());
        Ok(player)
    }

    fn handle_deregister(&mut self, buf: &[u8]) -> Result<String> {
        if buf.len() < 4 + MAX_NAME_LEN {
            return Err(anyhow!("deregister packet too short"));
        }
        let name = read_fixed_str(&buf[4..4 + MAX_NAME_LEN]);
        let before = self.players.len();
        self.players.retain(|p| p.name != name);
        if before == self.players.len() {
            return Err(anyhow!("player not found"));
        }
        self.games.retain(|g| g.dealer.name != name && g.players.iter().all(|p| p.name != name));
        Ok(name)
    }

    fn handle_end_game(&mut self, buf: &[u8]) -> Result<u16> {
        if buf.len() < 4 + 2 {
            return Err(anyhow!("end game packet too short"));
        }
        let game_id = u16::from_be_bytes([buf[4], buf[5]]);
        let before = self.games.len();
        self.games.retain(|g| g.game_id != game_id);
        if before == self.games.len() {
            return Err(anyhow!("game not found"));
        }
        Ok(game_id)
    }

    fn handle_start_game(&mut self, buf: &[u8]) -> Result<GameInfo> {
        if buf.len() < 4 + MAX_NAME_LEN + 1 {
            return Err(anyhow!("start game packet too short"));
        }
        let dealer_name = read_fixed_str(&buf[4..4 + MAX_NAME_LEN]);
        let num_additional = buf[4 + MAX_NAME_LEN];
        let dealer = self
            .find_player(&dealer_name)
            .ok_or_else(|| anyhow!("dealer not registered"))?
            .clone();
        let total_players = (num_additional as usize) + 1;
        if total_players < 2 || total_players > MAX_PLAYERS {
            return Err(anyhow!("invalid player count"));
        }
        if self.players.len() < total_players {
            return Err(anyhow!("not enough registered players"));
        }
        if self.games.len() >= MAX_GAMES {
            return Err(anyhow!("game limit reached"));
        }

        let mut chosen = Vec::with_capacity(total_players);
        chosen.push(dealer.clone());
        for p in &self.players {
            if p.name == dealer.name {
                continue;
            }
            if chosen.len() < total_players {
                chosen.push(p.clone());
            }
        }

        let game = GameInfo {
            game_id: (self.games.len() as u16) + 1,
            dealer,
            players: chosen,
        };
        self.games.push(game.clone());
        Ok(game)
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let socket = UdpSocket::bind(("0.0.0.0", args.port))?;
    println!("server: listening on {}", args.port);
    let mut mgr = Manager::new();
    let mut buf = [0u8; MAX_PACKET_SIZE];

    loop {
        let (len, src) = socket.recv_from(&mut buf)?;
        if len < 4 {
            continue;
        }
        let header = match PacketHeader::parse(&buf[..4]) {
            Ok(h) => h,
            Err(err) => {
                eprintln!("server: bad header from {src}: {err}");
                continue;
            }
        };
        println!(
            "server: got {:?} from {} (len={})",
            header.packet_type, src, len
        );
        match header.packet_type {
            PacketType::Register => match mgr.handle_register(&buf[..len]) {
                Ok(player) => {
                    println!("server: registered {}", player.name);
                    let resp = build_response(PacketType::Success, "Registered");
                    let _ = socket.send_to(&resp, src);
                }
                Err(err) => {
                    let resp = build_response(PacketType::Failure, &err.to_string());
                    let _ = socket.send_to(&resp, src);
                }
            },
            PacketType::QueryPlayers => {
                let resp = build_player_list(&mgr.players);
                let _ = socket.send_to(&resp, src);
            }
            PacketType::QueryGames => {
                let resp = build_game_list(&mgr.games);
                let _ = socket.send_to(&resp, src);
            }
            PacketType::StartGame => match mgr.handle_start_game(&buf[..len]) {
                Ok(game) => {
                    println!(
                        "server: started game {} dealer {} players {}",
                        game.game_id,
                        game.dealer.name,
                        game.players.len()
                    );
                    let mut payload = Vec::new();
                    PacketHeader {
                        packet_type: PacketType::NewGame,
                        length: (4 + GAME_INFO_WIRE_SIZE) as u16,
                    }
                    .write(&mut payload);
                    game.to_wire(&mut payload);
                    let _ = socket.send_to(&payload, game.dealer.socket_addr_mport());
                }
                Err(err) => {
                    let resp = build_response(PacketType::Failure, &err.to_string());
                    let _ = socket.send_to(&resp, src);
                }
            },
            PacketType::EndGame => match mgr.handle_end_game(&buf[..len]) {
                Ok(id) => {
                    println!("server: ended game {}", id);
                    let resp = build_response(PacketType::Success, "Game ended");
                    let _ = socket.send_to(&resp, src);
                }
                Err(err) => {
                    let resp = build_response(PacketType::Failure, &err.to_string());
                    let _ = socket.send_to(&resp, src);
                }
            },
            PacketType::Deregister => match mgr.handle_deregister(&buf[..len]) {
                Ok(name) => {
                    println!("server: deregistered {}", name);
                    let resp = build_response(PacketType::Success, "De-registered");
                    let _ = socket.send_to(&resp, src);
                }
                Err(err) => {
                    let resp = build_response(PacketType::Failure, &err.to_string());
                    let _ = socket.send_to(&resp, src);
                }
            },
            _ => {
                let resp = build_response(PacketType::Failure, "Unknown packet");
                let _ = socket.send_to(&resp, src);
            }
        }
    }
}
