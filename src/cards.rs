use rand::seq::SliceRandom;
use rand::thread_rng;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suit {
    Hearts,
    Diamonds,
    Clubs,
    Spades,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rank {
    Ace,
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Jack,
    Queen,
    King,
}

impl Rank {
    pub fn from_char(c: char) -> Option<Self> {
        match c {
            'A' => Some(Rank::Ace),
            '2' => Some(Rank::Two),
            '3' => Some(Rank::Three),
            '4' => Some(Rank::Four),
            '5' => Some(Rank::Five),
            '6' => Some(Rank::Six),
            '7' => Some(Rank::Seven),
            '8' => Some(Rank::Eight),
            '9' => Some(Rank::Nine),
            'T' => Some(Rank::Ten),
            'J' => Some(Rank::Jack),
            'Q' => Some(Rank::Queen),
            'K' => Some(Rank::King),
            _ => None,
        }
    }

    pub fn to_char(self) -> char {
        match self {
            Rank::Ace => 'A',
            Rank::Two => '2',
            Rank::Three => '3',
            Rank::Four => '4',
            Rank::Five => '5',
            Rank::Six => '6',
            Rank::Seven => '7',
            Rank::Eight => '8',
            Rank::Nine => '9',
            Rank::Ten => 'T',
            Rank::Jack => 'J',
            Rank::Queen => 'Q',
            Rank::King => 'K',
        }
    }

    pub fn all() -> [Rank; 13] {
        [
            Rank::Ace,
            Rank::Two,
            Rank::Three,
            Rank::Four,
            Rank::Five,
            Rank::Six,
            Rank::Seven,
            Rank::Eight,
            Rank::Nine,
            Rank::Ten,
            Rank::Jack,
            Rank::Queen,
            Rank::King,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Card {
    pub rank: Rank,
    pub suit: Suit,
}

impl Card {
    pub fn to_bytes(self) -> [u8; 2] {
        [self.rank.to_char() as u8, self.suit.to_char() as u8]
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 2 {
            return None;
        }
        let rank = Rank::from_char(bytes[0] as char)?;
        let suit = match bytes[1] as char {
            'H' => Suit::Hearts,
            'D' => Suit::Diamonds,
            'C' => Suit::Clubs,
            'S' => Suit::Spades,
            _ => return None,
        };
        Some(Card { rank, suit })
    }

    pub fn from_str(s: &str) -> Option<Self> {
        let bytes = s.as_bytes();
        Self::from_bytes(bytes)
    }
}

impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.rank.to_char(), self.suit.to_char())
    }
}

impl Suit {
    pub fn to_char(self) -> char {
        match self {
            Suit::Hearts => 'H',
            Suit::Diamonds => 'D',
            Suit::Clubs => 'C',
            Suit::Spades => 'S',
        }
    }
}

#[derive(Debug, Clone)]
pub struct Deck {
    cards: Vec<Card>,
    pub top: usize,
}

impl Deck {
    pub fn shuffled() -> Self {
        let mut cards = Vec::with_capacity(52);
        for rank in Rank::all() {
            cards.push(Card { rank, suit: Suit::Hearts });
            cards.push(Card { rank, suit: Suit::Diamonds });
            cards.push(Card { rank, suit: Suit::Clubs });
            cards.push(Card { rank, suit: Suit::Spades });
        }
        let mut rng = thread_rng();
        cards.shuffle(&mut rng);
        Deck { cards, top: 0 }
    }

    pub fn draw(&mut self) -> Option<Card> {
        if self.top >= self.cards.len() {
            None
        } else {
            let card = self.cards[self.top];
            self.top += 1;
            Some(card)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Hand {
    pub cards: Vec<Card>,
}

impl Hand {
    pub fn add(&mut self, card: Card) {
        self.cards.push(card);
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn ranks_present(&self) -> Vec<Rank> {
        let mut seen = Vec::new();
        for card in &self.cards {
            if !seen.contains(&card.rank) {
                seen.push(card.rank);
            }
        }
        seen
    }

    pub fn count_rank(&self, rank: Rank) -> usize {
        self.cards.iter().filter(|c| c.rank == rank).count()
    }

    pub fn take_rank(&mut self, rank: Rank) -> Vec<Card> {
        let mut taken = Vec::new();
        self.cards.retain(|c| {
            if c.rank == rank {
                taken.push(*c);
                false
            } else {
                true
            }
        });
        taken
    }
}

#[derive(Debug, Clone, Default)]
pub struct Books {
    pub books: Vec<(Rank, [Card; 4])>,
}

impl Books {
    pub fn add_book(&mut self, rank: Rank, cards: [Card; 4]) {
        self.books.push((rank, cards));
    }

    pub fn count(&self) -> usize {
        self.books.len()
    }
}

pub fn check_for_books(hand: &mut Hand, books: &mut Books) {
    for rank in Rank::all() {
        if hand.count_rank(rank) == 4 {
            let taken = hand.take_rank(rank);
            if taken.len() == 4 {
                let mut arr = [taken[0], taken[1], taken[2], taken[3]];
                books.add_book(rank, arr);
                println!("***** BOOK COMPLETED! *****");
                println!(
                    "{} {} {} {}",
                    arr[0].to_string(),
                    arr[1].to_string(),
                    arr[2].to_string(),
                    arr[3].to_string()
                );
                println!("***************************");
            }
        }
    }
}
