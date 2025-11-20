use anyhow::{anyhow, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};

pub const MAX_NAME_LEN: usize = 16;
pub const MAX_ADDR_LEN: usize = 16;
pub const MAX_PLAYERS: usize = 5;
pub const MAX_GAMES: usize = 10;
pub const MAX_PACKET_SIZE: usize = 2048;

pub const PLAYER_WIRE_SIZE: usize = MAX_NAME_LEN + MAX_ADDR_LEN + 6;
pub const GAME_INFO_WIRE_SIZE: usize = 2 + PLAYER_WIRE_SIZE + 1 + (MAX_PLAYERS * PLAYER_WIRE_SIZE);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum PacketType {
    Register = 1,
    QueryPlayers = 2,
    QueryGames = 3,
    StartGame = 4,
    EndGame = 5,
    Deregister = 6,
    Success = 10,
    Failure = 11,
    PlayerList = 12,
    GameList = 13,
    NewGame = 14,
    Setup = 20,
    Deal = 21,
    YourMove = 22,
    Ask = 23,
    Give = 24,
    GoFish = 25,
    DrawRequest = 26,
    DrawResponse = 27,
    Winner = 28,
}

impl PacketType {
    pub fn from_u16(raw: u16) -> Option<Self> {
        match raw {
            1 => Some(Self::Register),
            2 => Some(Self::QueryPlayers),
            3 => Some(Self::QueryGames),
            4 => Some(Self::StartGame),
            5 => Some(Self::EndGame),
            6 => Some(Self::Deregister),
            10 => Some(Self::Success),
            11 => Some(Self::Failure),
            12 => Some(Self::PlayerList),
            13 => Some(Self::GameList),
            14 => Some(Self::NewGame),
            20 => Some(Self::Setup),
            21 => Some(Self::Deal),
            22 => Some(Self::YourMove),
            23 => Some(Self::Ask),
            24 => Some(Self::Give),
            25 => Some(Self::GoFish),
            26 => Some(Self::DrawRequest),
            27 => Some(Self::DrawResponse),
            28 => Some(Self::Winner),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PacketHeader {
    pub packet_type: PacketType,
    pub length: u16,
}

impl PacketHeader {
    pub fn parse(buf: &[u8]) -> Result<Self> {
        if buf.len() < 4 {
            return Err(anyhow!("buffer too small for header"));
        }
        let packet_type = PacketType::from_u16(u16::from_be_bytes([buf[0], buf[1]]))
            .ok_or_else(|| anyhow!("unknown packet type"))?;
        let length = u16::from_be_bytes([buf[2], buf[3]]);
        Ok(PacketHeader { packet_type, length })
    }

    pub fn write(&self, buf: &mut Vec<u8>) {
        buf.extend_from_slice(&(self.packet_type as u16).to_be_bytes());
        buf.extend_from_slice(&self.length.to_be_bytes());
    }
}

#[derive(Debug, Clone)]
pub struct PlayerInfo {
    pub name: String,
    pub address: String,
    pub mport: u16,
    pub rport: u16,
    pub pport: u16,
}

impl PlayerInfo {
    pub fn to_wire(&self, out: &mut Vec<u8>) {
        write_fixed_str(out, &self.name, MAX_NAME_LEN);
        write_fixed_str(out, &self.address, MAX_ADDR_LEN);
        out.extend_from_slice(&self.mport.to_be_bytes());
        out.extend_from_slice(&self.rport.to_be_bytes());
        out.extend_from_slice(&self.pport.to_be_bytes());
    }

    pub fn from_wire(buf: &[u8]) -> Result<(Self, usize)> {
        if buf.len() < PLAYER_WIRE_SIZE {
            return Err(anyhow!("buffer too small for player"));
        }
        let name = read_fixed_str(&buf[..MAX_NAME_LEN]);
        let address = read_fixed_str(&buf[MAX_NAME_LEN..MAX_NAME_LEN + MAX_ADDR_LEN]);
        let mport = u16::from_be_bytes([buf[MAX_NAME_LEN + MAX_ADDR_LEN], buf[MAX_NAME_LEN + MAX_ADDR_LEN + 1]]);
        let rport =
            u16::from_be_bytes([buf[MAX_NAME_LEN + MAX_ADDR_LEN + 2], buf[MAX_NAME_LEN + MAX_ADDR_LEN + 3]]);
        let pport =
            u16::from_be_bytes([buf[MAX_NAME_LEN + MAX_ADDR_LEN + 4], buf[MAX_NAME_LEN + MAX_ADDR_LEN + 5]]);

        Ok((
            PlayerInfo {
                name,
                address,
                mport,
                rport,
                pport,
            },
            PLAYER_WIRE_SIZE,
        ))
    }

    pub fn socket_addr_mport(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(
            self.address
                .parse::<Ipv4Addr>()
                .unwrap_or(Ipv4Addr::UNSPECIFIED),
            self.mport,
        ))
    }
}

fn write_fixed_str(buf: &mut Vec<u8>, value: &str, max_len: usize) {
    let mut arr = vec![0u8; max_len];
    let bytes = value.as_bytes();
    let len = bytes.len().min(max_len.saturating_sub(1));
    arr[..len].copy_from_slice(&bytes[..len]);
    buf.extend_from_slice(&arr);
}

pub fn read_fixed_str(buf: &[u8]) -> String {
    let first_nul = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..first_nul]).to_string()
}

#[derive(Debug, Clone)]
pub struct GameInfo {
    pub game_id: u16,
    pub dealer: PlayerInfo,
    pub players: Vec<PlayerInfo>,
}

impl GameInfo {
    pub fn to_wire(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.game_id.to_be_bytes());
        self.dealer.to_wire(out);
        out.push(self.players.len() as u8);
        for p in &self.players {
            p.to_wire(out);
        }
        // Pad remaining players to maintain C layout
        for _ in self.players.len()..MAX_PLAYERS {
            out.extend(std::iter::repeat(0).take(PLAYER_WIRE_SIZE));
        }
    }

    pub fn from_wire(buf: &[u8]) -> Result<(Self, usize)> {
        if buf.len() < GAME_INFO_WIRE_SIZE {
            return Err(anyhow!("buffer too small for game info"));
        }
        let game_id = u16::from_be_bytes([buf[0], buf[1]]);
        let (dealer, used1) = PlayerInfo::from_wire(&buf[2..])?;
        let num_players = buf[2 + used1];
        let mut cursor = 3 + used1;
        let mut players = Vec::new();
        for _ in 0..num_players {
            let (player, used) = PlayerInfo::from_wire(&buf[cursor..])?;
            players.push(player);
            cursor += used;
        }
        // Skip padding
        Ok((
            GameInfo {
                game_id,
                dealer,
                players,
            },
            GAME_INFO_WIRE_SIZE,
        ))
    }
}

pub fn build_register(player: &PlayerInfo) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + PLAYER_WIRE_SIZE);
    PacketHeader {
        packet_type: PacketType::Register,
        length: (4 + PLAYER_WIRE_SIZE) as u16,
    }
    .write(&mut buf);
    player.to_wire(&mut buf);
    buf
}

pub fn build_query(ty: PacketType) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4);
    PacketHeader {
        packet_type: ty,
        length: 4,
    }
    .write(&mut buf);
    buf
}

pub fn build_start_game(dealer: &str, additional: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + MAX_NAME_LEN + 1);
    PacketHeader {
        packet_type: PacketType::StartGame,
        length: (4 + MAX_NAME_LEN + 1) as u16,
    }
    .write(&mut buf);
    write_fixed_str(&mut buf, dealer, MAX_NAME_LEN);
    buf.push(additional);
    buf
}

pub fn build_end_game(game_id: u16, player_name: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + 2 + MAX_NAME_LEN);
    PacketHeader {
        packet_type: PacketType::EndGame,
        length: (4 + 2 + MAX_NAME_LEN) as u16,
    }
    .write(&mut buf);
    buf.extend_from_slice(&game_id.to_be_bytes());
    write_fixed_str(&mut buf, player_name, MAX_NAME_LEN);
    buf
}

pub fn build_deregister(player_name: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + MAX_NAME_LEN);
    PacketHeader {
        packet_type: PacketType::Deregister,
        length: (4 + MAX_NAME_LEN) as u16,
    }
    .write(&mut buf);
    write_fixed_str(&mut buf, player_name, MAX_NAME_LEN);
    buf
}

pub fn build_response(kind: PacketType, message: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(4 + 128);
    PacketHeader {
        packet_type: kind,
        length: (4 + 128) as u16,
    }
    .write(&mut buf);
    write_fixed_str(&mut buf, message, 128);
    buf
}

pub fn build_player_list(players: &[PlayerInfo]) -> Vec<u8> {
    let count = players.len().min(MAX_PLAYERS);
    let mut buf = Vec::with_capacity(4 + 1 + count * PLAYER_WIRE_SIZE);
    PacketHeader {
        packet_type: PacketType::PlayerList,
        length: (4 + 1 + count * PLAYER_WIRE_SIZE) as u16,
    }
    .write(&mut buf);
    buf.push(count as u8);
    for p in players.iter().take(count) {
        p.to_wire(&mut buf);
    }
    buf
}

pub fn build_game_list(games: &[GameInfo]) -> Vec<u8> {
    let count = games.len().min(MAX_GAMES);
    let mut buf = Vec::with_capacity(4 + 1 + count * GAME_INFO_WIRE_SIZE);
    PacketHeader {
        packet_type: PacketType::GameList,
        length: (4 + 1 + count * GAME_INFO_WIRE_SIZE) as u16,
    }
    .write(&mut buf);
    buf.push(count as u8);
    for g in games.iter().take(count) {
        g.to_wire(&mut buf);
    }
    buf
}

pub fn parse_player_list(buf: &[u8]) -> Result<Vec<PlayerInfo>> {
    if buf.len() < 5 {
        return Err(anyhow!("player list too small"));
    }
    let count = buf[4] as usize;
    let mut players = Vec::new();
    let mut cursor = 5;
    for _ in 0..count {
        let (player, used) = PlayerInfo::from_wire(&buf[cursor..])?;
        players.push(player);
        cursor += used;
    }
    Ok(players)
}

pub fn parse_game_list(buf: &[u8]) -> Result<Vec<GameInfo>> {
    if buf.len() < 5 {
        return Err(anyhow!("game list too small"));
    }
    let count = buf[4] as usize;
    let mut games = Vec::new();
    let mut cursor = 5;
    for _ in 0..count {
        let (game, used) = GameInfo::from_wire(&buf[cursor..])?;
        games.push(game);
        cursor += used;
    }
    Ok(games)
}

pub fn parse_new_game(buf: &[u8]) -> Result<GameInfo> {
    let (_, header_len) = PacketHeader::parse(buf).map(|h| (h, 4))?;
    let (game, _) = GameInfo::from_wire(&buf[header_len..])?;
    Ok(game)
}

pub fn socket_from_player(player: &PlayerInfo, port: u16) -> SocketAddr {
    let ipv4: Ipv4Addr = player
        .address
        .parse::<Ipv4Addr>()
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    SocketAddr::V4(SocketAddrV4::new(ipv4, port))
}

pub fn socket_from_addr_port(addr: &str, port: u16) -> SocketAddr {
    let ipv4: IpAddr = addr.parse::<Ipv4Addr>().unwrap_or(Ipv4Addr::UNSPECIFIED).into();
    SocketAddr::V4(SocketAddrV4::new(ipv4.into(), port))
}
