use crate::cards::{Books, Card, Deck, Hand, Rank};
use crate::protocol::PlayerInfo;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Condvar, Mutex};

#[derive(Debug)]
pub struct GameState {
    pub self_player: Option<PlayerInfo>,
    pub game_players: Vec<PlayerInfo>,
    pub clockwise_neighbor: Option<PlayerInfo>,
    pub is_dealer: bool,
    pub game_active: bool,
    pub hand: Hand,
    pub books: Books,
    pub deck: Option<Deck>,
    pub auto_play: bool,
    pub pending_move: Option<(String, Rank)>,
}

impl Default for GameState {
    fn default() -> Self {
        Self {
            self_player: None,
            game_players: Vec::new(),
            clockwise_neighbor: None,
            is_dealer: false,
            game_active: false,
            hand: Hand::default(),
            books: Books::default(),
            deck: None,
            auto_play: true,
            pending_move: None,
        }
    }
}

#[derive(Debug)]
pub struct SharedState {
    pub inner: Mutex<GameState>,
    pub move_cv: Condvar,
}

impl SharedState {
    pub fn new() -> Self {
        SharedState {
            inner: Mutex::new(GameState::default()),
            move_cv: Condvar::new(),
        }
    }

    pub fn set_pending_move(&self, target: String, rank: Rank) {
        let mut guard = self.inner.lock().unwrap();
        guard.pending_move = Some((target, rank));
        self.move_cv.notify_all();
    }

    pub fn clear_game(&self) {
        let mut guard = self.inner.lock().unwrap();
        guard.game_players.clear();
        guard.clockwise_neighbor = None;
        guard.game_active = false;
        guard.hand.cards.clear();
        guard.books = Books::default();
        guard.deck = None;
    }
}

pub fn socket_addr_from_player(player: &PlayerInfo, port_selector: fn(&PlayerInfo) -> u16) -> SocketAddr {
    let ip: IpAddr = player
        .address
        .parse::<Ipv4Addr>()
        .unwrap_or_else(|_| Ipv4Addr::UNSPECIFIED)
        .into();
    SocketAddr::V4(SocketAddrV4::new(ip.into(), port_selector(player)))
}

pub fn log_hand(hand: &Hand) {
    let cards: Vec<String> = hand.cards.iter().map(|c| c.to_string()).collect();
    println!("Your hand ({} cards): {}", hand.len(), cards.join(" "));
}

pub fn draw_from_deck(deck: &mut Option<Deck>) -> Option<Card> {
    match deck {
        Some(ref mut d) => d.draw(),
        None => None,
    }
}
