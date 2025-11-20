use anyhow::{anyhow, Context, Result};
use clap::Parser;
use distributed_rust_gofish::cards::{check_for_books, Card, Deck, Hand, Rank};
use distributed_rust_gofish::protocol::*;
use distributed_rust_gofish::state::{draw_from_deck, log_hand, socket_addr_from_player, SharedState};
use rand::seq::SliceRandom;
use rand::thread_rng;
use std::io::{self, Write};
use std::net::{SocketAddr, UdpSocket};
use std::str;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Parser, Debug)]
struct Args {
    /// Manager IP address (IPv4)
    manager_ip: String,
    /// Manager UDP port
    manager_port: u16,
}

fn recv_packet(sock: &UdpSocket, buf: &mut [u8]) -> Result<(PacketHeader, usize, SocketAddr)> {
    let (len, addr) = sock.recv_from(buf)?;
    if len < 4 {
        return Err(anyhow!("packet truncated"));
    }
    let header = PacketHeader::parse(&buf[..4])?;
    Ok((header, len, addr))
}

fn wait_for_response(sock: &UdpSocket, buf: &mut [u8]) -> Result<(PacketHeader, usize)> {
    let (h, len, _) = recv_packet(sock, buf)?;
    Ok((h, len))
}

fn parse_card(bytes: &[u8]) -> Option<Card> {
    Card::from_bytes(bytes)
}

fn send_setup(
    send_sock: &UdpSocket,
    target: &PlayerInfo,
    players: &[PlayerInfo],
) -> Result<()> {
    let addr = socket_addr_from_player(target, |p| p.rport);
    send_sock.send_to(b"setup", addr)?;
    let len = players.len() as u16;
    send_sock.send_to(&len.to_ne_bytes(), addr)?;
    for p in players {
        let line = format!("{} {} {} {} {}", p.name, p.address, p.mport, p.rport, p.pport);
        send_sock.send_to(line.as_bytes(), addr)?;
    }
    Ok(())
}

fn dealer_start_game(shared: &Arc<SharedState>, game: GameInfo) -> Result<()> {
    // set up state
    {
        let mut st = shared.inner.lock().unwrap();
        st.game_players = game.players.clone();
        st.is_dealer = st
            .self_player
            .as_ref()
            .map(|me| me.name == game.dealer.name)
            .unwrap_or(false);
        st.game_active = true;
        st.hand = Hand::default();
        st.books = Default::default();
        st.deck = Some(Deck::shuffled());
        st.clockwise_neighbor = None;
        if let Some(me) = st.self_player.clone() {
            if let Some(idx) = st.game_players.iter().position(|p| p.name == me.name) {
                let next_idx = (idx + 1) % st.game_players.len();
                st.clockwise_neighbor = Some(st.game_players[next_idx].clone());
            }
        }
    }

    let me = {
        let st = shared.inner.lock().unwrap();
        st.self_player.clone().ok_or_else(|| anyhow!("not registered"))?
    };

    let send_sock = UdpSocket::bind(("0.0.0.0", 0))?;

    // forward setup to first other player
    {
        let st = shared.inner.lock().unwrap();
        if let Some(first_other) = st
            .game_players
            .iter()
            .find(|p| p.name != me.name)
            .cloned()
        {
            send_setup(&send_sock, &first_other, &st.game_players)?;
        }
    }

    // deal cards
    {
        let mut st = shared.inner.lock().unwrap();
        let cards_per_player = if st.game_players.len() < 4 { 7 } else { 5 };
        if let Some(deck) = &mut st.deck {
            for _ in 0..cards_per_player {
                if let Some(card) = deck.draw() {
                    st.hand.add(card);
                }
            }
            println!("Dealer received {} cards", cards_per_player);
            log_hand(&st.hand);
        }

        for target in st.game_players.iter().filter(|p| p.name != me.name) {
            let addr = socket_addr_from_player(target, |p| p.pport);
            send_sock.send_to(b"deal", addr)?;
            send_sock.send_to(&[cards_per_player as u8], addr)?;
            if let Some(deck) = &mut st.deck {
                for _ in 0..cards_per_player {
                    if let Some(card) = deck.draw() {
                        send_sock.send_to(&card.to_bytes(), addr)?;
                    }
                }
            }
        }
        check_for_books(&mut st.hand, &mut st.books);
    }

    // start first turn
    {
        let st = shared.inner.lock().unwrap();
        if let Some(next) = st.clockwise_neighbor.clone() {
            let addr = socket_addr_from_player(&next, |p| p.rport);
            send_sock.send_to(b"your-move", addr)?;
            println!("Sent your-move to {}", next.name);
        }
    }

    Ok(())
}

fn ring_loop(shared: Arc<SharedState>, ring_port: u16) -> Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", ring_port))?;
    let send_sock = UdpSocket::bind(("0.0.0.0", 0))?;
    let mut buf = [0u8; 512];
    println!("ring: listening on {}", ring_port);

    loop {
        let (len, src) = sock.recv_from(&mut buf)?;
        let msg = str::from_utf8(&buf[..len]).unwrap_or("");
        match msg {
            "setup" => {
                // receive player list length
                let (len_bytes, _) = {
                    let (l, _) = sock.recv_from(&mut buf)?;
                    (l, ())
                };
                if len_bytes < 2 {
                    continue;
                }
                let count = u16::from_ne_bytes([buf[0], buf[1]]);
                let mut players = Vec::new();
                for _ in 0..count {
                    let (plen, _) = sock.recv_from(&mut buf)?;
                    let line = str::from_utf8(&buf[..plen]).unwrap_or("").trim().to_string();
                    let parts: Vec<_> = line.split_whitespace().collect();
                    if parts.len() != 5 {
                        continue;
                    }
                    let info = PlayerInfo {
                        name: parts[0].to_string(),
                        address: parts[1].to_string(),
                        mport: parts[2].parse().unwrap_or(0),
                        rport: parts[3].parse().unwrap_or(0),
                        pport: parts[4].parse().unwrap_or(0),
                    };
                    players.push(info);
                }

                {
                    let mut st = shared.inner.lock().unwrap();
                    st.game_players = players.clone();
                    st.game_active = true;
                    st.hand = Hand::default();
                    st.books = Default::default();
                    st.is_dealer = false;
                    if let Some(me) = st.self_player.clone() {
                        if let Some(idx) = st.game_players.iter().position(|p| p.name == me.name) {
                            let next_idx = (idx + 1) % st.game_players.len();
                            st.clockwise_neighbor = Some(st.game_players[next_idx].clone());
                        }
                    }
                }

                let st = shared.inner.lock().unwrap();
                // forward unless back to dealer (first player)
                if let Some(next) = st.clockwise_neighbor.clone() {
                    if next.name != st.game_players.get(0).map(|p| p.name.clone()).unwrap_or_default() {
                        send_setup(&send_sock, &next, &st.game_players)?;
                        println!("ring: forwarded setup to {}", next.name);
                    }
                }
            }
            "your-move" => {
                let mut rng = thread_rng();
                let mut target: Option<PlayerInfo> = None;
                let mut ask_rank: Option<Rank> = None;
                {
                    let mut st = shared.inner.lock().unwrap();
                    if st.hand.cards.is_empty() {
                        if st.is_dealer {
                            if let Some(card) = draw_from_deck(&mut st.deck) {
                                println!("Drew {}", card);
                                st.hand.add(card);
                            }
                        }
                    }
                    let ranks = st.hand.ranks_present();
                    if ranks.is_empty() {
                        println!("No cards to play, passing.");
                    } else {
                        if st.auto_play {
                            ask_rank = ranks.choose(&mut rng).copied();
                            let mut others: Vec<_> = st
                                .game_players
                                .iter()
                                .filter(|p| st.self_player.as_ref().map(|me| me.name != p.name).unwrap_or(true))
                                .cloned()
                                .collect();
                            if let Some(choice) = others.choose(&mut rng) {
                                target = Some(choice.clone());
                            }
                        } else {
                            while st.pending_move.is_none() {
                                st = shared.move_cv.wait(st).unwrap();
                            }
                            if let Some((name, rank)) = st.pending_move.take() {
                                ask_rank = Some(rank);
                                target = st.game_players.iter().find(|p| p.name == name).cloned();
                            }
                        }
                    }
                }

                if let (Some(target), Some(rank)) = (target, ask_rank) {
                    println!("Asking {} for {}", target.name, rank.to_char());
                    let addr = socket_addr_from_player(&target, |p| p.pport);
                    let msg = format!("ask {}", rank.to_char());
                    send_sock.send_to(msg.as_bytes(), addr)?;
                    thread::sleep(Duration::from_millis(300));
                    let mut st = shared.inner.lock().unwrap();
                    check_for_books(&mut st.hand, &mut st.books);
                }

                {
                    let st = shared.inner.lock().unwrap();
                    let done = st.books.count() >= 13
                        || (st.is_dealer
                            && st
                                .deck
                                .as_ref()
                                .map(|d| d.top >= 52)
                                .unwrap_or(false)
                            && st.hand.cards.is_empty());
                    if done {
                        if let Some(next) = st.clockwise_neighbor.clone() {
                            let addr = socket_addr_from_player(&next, |p| p.rport);
                            send_sock.send_to(b"winner", addr)?;
                            let winner = st
                                .self_player
                                .as_ref()
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "Unknown".into());
                            send_sock.send_to(winner.as_bytes(), addr)?;
                        }
                        continue;
                    }
                }

                // pass turn
                let st = shared.inner.lock().unwrap();
                if let Some(next) = st.clockwise_neighbor.clone() {
                    let addr = socket_addr_from_player(&next, |p| p.rport);
                    send_sock.send_to(b"your-move", addr)?;
                    println!("Passed turn to {}", next.name);
                }
            }
            "winner" => {
                let (len2, _) = sock.recv_from(&mut buf)?;
                let name = str::from_utf8(&buf[..len2]).unwrap_or("unknown");
                println!("**********************************");
                println!("GAME OVER! Winner: {}", name);
                println!("**********************************");
                {
                    let mut st = shared.inner.lock().unwrap();
                    st.game_active = false;
                }
                let st = shared.inner.lock().unwrap();
                if let Some(next) = st.clockwise_neighbor.clone() {
                    if next.name != name {
                        let addr = socket_addr_from_player(&next, |p| p.rport);
                        send_sock.send_to(b"winner", addr)?;
                        send_sock.send_to(name.as_bytes(), addr)?;
                    }
                }
            }
            _ => {
                println!("ring: unknown message '{}' from {}", msg, src);
            }
        }
    }
}

fn player_loop(shared: Arc<SharedState>, player_port: u16) -> Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", player_port))?;
    let send_sock = UdpSocket::bind(("0.0.0.0", 0))?;
    let mut buf = [0u8; 512];
    println!("player: listening on {}", player_port);
    loop {
        let (len, src) = sock.recv_from(&mut buf)?;
        let msg = str::from_utf8(&buf[..len]).unwrap_or("");
        let mut parts = msg.split_whitespace();
        let cmd = parts.next().unwrap_or("");
        match cmd {
            "deal" => {
                let (nlen, _) = sock.recv_from(&mut buf)?;
                if nlen == 0 {
                    continue;
                }
                let num_cards = buf[0] as usize;
                for _ in 0..num_cards {
                    let (clen, _) = sock.recv_from(&mut buf)?;
                    if clen >= 2 {
                        if let Some(card) = parse_card(&buf[..clen]) {
                            let mut st = shared.inner.lock().unwrap();
                            st.hand.add(card);
                        }
                    }
                }
                let mut st = shared.inner.lock().unwrap();
                log_hand(&st.hand);
                check_for_books(&mut st.hand, &mut st.books);
            }
            "ask" => {
                let rank_char = parts.next().and_then(|r| r.chars().next());
                if let Some(rank_char) = rank_char {
                    let rank = Rank::from_char(rank_char).unwrap();
                    let mut st = shared.inner.lock().unwrap();
                    let cards = st.hand.take_rank(rank);
                    if cards.is_empty() {
                        send_sock.send_to(b"gofish", src)?;
                    } else {
                        let header = format!("give {}", cards.len());
                        send_sock.send_to(header.as_bytes(), src)?;
                        for card in cards {
                            send_sock.send_to(&card.to_bytes(), src)?;
                        }
                        check_for_books(&mut st.hand, &mut st.books);
                    }
                }
            }
            "give" => {
                let count: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                for _ in 0..count {
                    let (clen, _) = sock.recv_from(&mut buf)?;
                    if clen >= 2 {
                        if let Some(card) = parse_card(&buf[..clen]) {
                            let mut st = shared.inner.lock().unwrap();
                            st.hand.add(card);
                        }
                    }
                }
                let mut st = shared.inner.lock().unwrap();
                log_hand(&st.hand);
                check_for_books(&mut st.hand, &mut st.books);
            }
            "gofish" => {
                let mut st = shared.inner.lock().unwrap();
                if st.is_dealer {
                    if let Some(card) = draw_from_deck(&mut st.deck) {
                        println!("Drew {}", card);
                        st.hand.add(card);
                        check_for_books(&mut st.hand, &mut st.books);
                    } else {
                        println!("Stock empty");
                    }
                } else if let Some(dealer) = st.game_players.first().cloned() {
                    let addr = socket_addr_from_player(&dealer, |p| p.pport);
                    send_sock.send_to(b"draw-request", addr)?;
                }
            }
            "draw-request" => {
                let mut st = shared.inner.lock().unwrap();
                if st.is_dealer {
                    if let Some(card) = draw_from_deck(&mut st.deck) {
                        send_sock.send_to(&card.to_bytes(), src)?;
                    } else {
                        send_sock.send_to(b"---", src)?;
                    }
                }
            }
            _ => {
                // maybe receiving card from dealer draw
                if len >= 2 {
                    if let Some(card) = parse_card(&buf[..len]) {
                        let mut st = shared.inner.lock().unwrap();
                        st.hand.add(card);
                        check_for_books(&mut st.hand, &mut st.books);
                    }
                }
            }
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let manager_addr: SocketAddr = format!("{}:{}", args.manager_ip, args.manager_port)
        .parse()
        .context("invalid manager address")?;
    let shared = Arc::new(SharedState::new());
    let mut manager_socket: Option<UdpSocket> = None;
    let mut buf = [0u8; MAX_PACKET_SIZE];
    let mut ring_thread: Option<thread::JoinHandle<()>> = None;
    let mut player_thread_handle: Option<thread::JoinHandle<()>> = None;

    loop {
        println!();
        println!("Commands:");
        println!("register <name> <ip> <mport> <rport> <pport> [manual]");
        println!("query players|games");
        println!("start <game> <dealer-name> <k>");
        println!("end <game-id> <name>");
        println!("de-register <name>");
        println!("move <player> <rank>");
        println!("quit");
        print!("> ");
        io::stdout().flush().ok();
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim();
        let mut parts = line.split_whitespace();
        let cmd = match parts.next() {
            Some(c) => c,
            None => continue,
        };

        match cmd {
            "register" => {
                let name = match parts.next() {
                    Some(v) => v,
                    None => {
                        println!("name required");
                        continue;
                    }
                };
                let addr = match parts.next() {
                    Some(v) => v,
                    None => {
                        println!("ip required");
                        continue;
                    }
                };
                let mport: u16 = match parts.next().and_then(|p| p.parse().ok()) {
                    Some(v) => v,
                    None => {
                        println!("mport required");
                        continue;
                    }
                };
                let rport: u16 = match parts.next().and_then(|p| p.parse().ok()) {
                    Some(v) => v,
                    None => {
                        println!("rport required");
                        continue;
                    }
                };
                let pport: u16 = match parts.next().and_then(|p| p.parse().ok()) {
                    Some(v) => v,
                    None => {
                        println!("pport required");
                        continue;
                    }
                };
                let mode = parts.next();
                let auto_play = mode.map(|m| m != "manual").unwrap_or(true);

                let info = PlayerInfo {
                    name: name.to_string(),
                    address: addr.to_string(),
                    mport,
                    rport,
                    pport,
                };

                let sock = UdpSocket::bind(("0.0.0.0", mport))?;
                let packet = build_register(&info);
                sock.send_to(&packet, manager_addr)?;
                match wait_for_response(&sock, &mut buf) {
                    Ok((header, _)) if header.packet_type == PacketType::Success => {
                        println!("Registration successful.");
                        {
                            let mut st = shared.inner.lock().unwrap();
                            st.self_player = Some(info.clone());
                            st.auto_play = auto_play;
                        }
                        manager_socket = Some(sock.try_clone()?);
                        if ring_thread.is_none() {
                            let shared_clone = Arc::clone(&shared);
                            let handle = thread::spawn(move || {
                                if let Err(err) = ring_loop(shared_clone, rport) {
                                    eprintln!("ring thread error: {err}");
                                }
                            });
                            ring_thread = Some(handle);
                        }
                        if player_thread_handle.is_none() {
                            let shared_clone = Arc::clone(&shared);
                            let handle = thread::spawn(move || {
                                if let Err(err) = player_loop(shared_clone, pport) {
                                    eprintln!("player thread error: {err}");
                                }
                            });
                            player_thread_handle = Some(handle);
                        }
                    }
                    Ok((_, _)) => {
                        println!("Registration failed");
                    }
                    Err(err) => {
                        println!("Registration failed: {err}");
                    }
                }
            }
            "query" => {
                let which = parts.next().unwrap_or("");
                let sock = match manager_socket.as_ref() {
                    Some(s) => s,
                    None => {
                        println!("register first");
                        continue;
                    }
                };
                let ptype = match which {
                    "players" => PacketType::QueryPlayers,
                    "games" => PacketType::QueryGames,
                    _ => {
                        println!("unknown query");
                        continue;
                    }
                };
                let pkt = build_query(ptype);
                sock.send_to(&pkt, manager_addr)?;
                let (header, len) = wait_for_response(sock, &mut buf)?;
                match header.packet_type {
                    PacketType::PlayerList => {
                        if let Ok(players) = parse_player_list(&buf[..len]) {
                            println!("Registered players:");
                            for p in players {
                                println!(
                                    "- {} {} m:{} r:{} p:{}",
                                    p.name, p.address, p.mport, p.rport, p.pport
                                );
                            }
                        }
                    }
                    PacketType::GameList => {
                        if let Ok(games) = parse_game_list(&buf[..len]) {
                            println!("Games:");
                            for g in games {
                                println!(
                                    "- id {} dealer {} players {}",
                                    g.game_id,
                                    g.dealer.name,
                                    g.players.len()
                                );
                            }
                        }
                    }
                    PacketType::Failure => {
                        println!("Query failed");
                    }
                    _ => {}
                }
            }
            "start" => {
                let _game_tag = parts.next(); // ignored placeholder
                let dealer = match parts.next() {
                    Some(v) => v,
                    None => {
                        println!("dealer required");
                        continue;
                    }
                };
                let addl: u8 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let sock = match manager_socket.as_ref() {
                    Some(s) => s,
                    None => {
                        println!("register first");
                        continue;
                    }
                };
                let pkt = build_start_game(dealer, addl);
                sock.send_to(&pkt, manager_addr)?;
                let (header, len) = wait_for_response(sock, &mut buf)?;
                if header.packet_type == PacketType::NewGame {
                    if let Ok(game) = parse_new_game(&buf[..len]) {
                        println!(
                            "New game {} dealer {} players {}",
                            game.game_id,
                            game.dealer.name,
                            game.players.len()
                        );
                        dealer_start_game(&shared, game)?;
                    }
                } else {
                    println!("Start failed");
                }
            }
            "de-register" => {
                let name = parts.next().unwrap_or("");
                let sock = match manager_socket.as_ref() {
                    Some(s) => s,
                    None => {
                        println!("register first");
                        continue;
                    }
                };
                let pkt = build_deregister(name);
                sock.send_to(&pkt, manager_addr)?;
                let (header, _) = wait_for_response(sock, &mut buf)?;
                if header.packet_type == PacketType::Success {
                    println!("Deregistered.");
                } else {
                    println!("De-register failed.");
                }
            }
            "end" => {
                let game_id: u16 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let name = parts.next().unwrap_or("");
                let sock = match manager_socket.as_ref() {
                    Some(s) => s,
                    None => {
                        println!("register first");
                        continue;
                    }
                };
                let pkt = build_end_game(game_id, name);
                sock.send_to(&pkt, manager_addr)?;
                let (header, _) = wait_for_response(sock, &mut buf)?;
                if header.packet_type == PacketType::Success {
                    println!("Game ended.");
                } else {
                    println!("End game failed.");
                }
            }
            "move" => {
                let target = parts.next().unwrap_or("").to_string();
                let rank_char = parts.next().and_then(|r| r.chars().next());
                if let Some(rank_char) = rank_char {
                    if let Some(rank) = Rank::from_char(rank_char) {
                        shared.set_pending_move(target, rank);
                    }
                }
            }
            "quit" => {
                println!("Quitting...");
                break;
            }
            _ => println!("Unknown command"),
        }
    }

    if let Some(handle) = ring_thread.take() {
        let _ = handle.join();
    }
    if let Some(handle) = player_thread_handle.take() {
        let _ = handle.join();
    }
    Ok(())
}
