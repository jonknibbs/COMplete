//! A mock dial-up online service for the Game.com Internet cartridge to call
//! through the emulated [`Modem`](crate::link::modem::Modem).
//!
//! The cart's own service is long gone, so this stands in for it: a login,
//! mail (with automatic replies), a small text web, news and help, all
//! offline and deterministic. Every screen fits the 32x18 characters of the
//! cart's 80x24 terminal that are visible without panning. It answers any
//! number and accepts any username and password. The password prompt is
//! exactly `Password: `, which the cart's Join flow answers by itself.

use crate::link::modem::Remote;

/// Visible terminal width in characters.
pub const WIDTH: usize = 32;
/// Longest line the service accepts.
const INPUT_LIMIT: usize = 60;
const NAME_LIMIT: usize = 16;
/// Most lines one message may hold.
const BODY_LINE_LIMIT: usize = 40;
/// Most messages the mailbox keeps.
const MAILBOX_LIMIT: usize = 50;

const CLEAR: &str = "\x1b[2J\x1b[H";
const INVERSE: &str = "\x1b[7m";
const NORMAL: &str = "\x1b[0m";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub from: String,
    pub subject: String,
    pub body: String,
    pub unread: bool,
}

impl Mail {
    fn new(from: &str, subject: &str, body: &str) -> Mail {
        Mail {
            from: from.into(),
            subject: subject.into(),
            body: body.into(),
            unread: true,
        }
    }
}

fn starting_mail() -> Vec<Mail> {
    vec![
        Mail::new(
            "Service Desk",
            "Welcome aboard",
            "Thanks for calling the mock online service. Nothing here touches the \
             real internet: mail, web pages and news are all built into the \
             emulator. Try sending yourself a message from the mail menu.",
        ),
        Mail::new(
            "Pen Pal",
            "Greetings",
            "Hi! I heard you got your handheld online. Write back and tell me \
             what you are playing.",
        ),
    ]
}

struct Page {
    address: &'static str,
    title: &'static str,
    body: &'static str,
    links: &'static [(&'static str, &'static str)],
}

const PAGES: &[Page] = &[
    Page {
        address: "home",
        title: "MOCK WEB",
        body: "Welcome to the mock web. These pages are built into the emulator; \
               real sites would need a network bridge.",
        links: &[
            ("Cartridges", "carts"),
            ("Terminal tips", "tips"),
            ("Weather", "weather"),
            ("About this service", "about"),
        ],
    },
    Page {
        address: "carts",
        title: "CARTRIDGES",
        body: "Some cartridges for the system: Sonic Jam, Lights Out, Frogger, \
               Centipede, Monopoly, Scrabble, Jeopardy!, Wheel of Fortune and \
               Tiger Web Link.",
        links: &[("Home", "home")],
    },
    Page {
        address: "tips",
        title: "TERMINAL TIPS",
        body: "The terminal is 80 columns wide; the arrow buttons pan the view. \
               Ky opens the keyboard and its return key sends a line. Exit \
               hangs up the modem.",
        links: &[("Home", "home")],
    },
    Page {
        address: "weather",
        title: "WEATHER",
        body: "Forecast for Emulator City: clear skies, 59.7 frames per second, \
               with a light breeze of bits from the north.",
        links: &[("Home", "home")],
    },
    Page {
        address: "about",
        title: "ABOUT",
        body: "This service is a mock written for Game.comPLETE, so the \
               Internet cartridge has somewhere to call. It answers any number \
               and accepts any name and password.",
        links: &[("Home", "home")],
    },
];

const NEWS: &[(&str, &str)] = &[
    (
        "Handheld dials in again",
        "A handheld from 1997 went online today through an emulated modem. \
         Witnesses report a CONNECT message and much excitement.",
    ),
    (
        "Mock service opens",
        "A new online service opened its doors. It has no doors. It also has \
         no real internet, but the mail is reliable.",
    ),
    (
        "Bits forecast to rise",
        "Analysts expect more bits per second once someone builds a TCP \
         bridge for the modem.",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Username,
    Password,
    Main,
    MailList,
    MailRead(usize),
    ComposeTo,
    ComposeSubject,
    ComposeBody,
    /// A message was sent; Enter returns to the mail list.
    MailSent,
    Web(usize),
    WebAddress(usize),
    News,
    /// Showing a news story; Enter returns to the headlines.
    NewsStory,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Escape {
    None,
    Esc,
    Csi,
}

#[derive(Debug, Clone)]
pub struct MockService {
    state: State,
    connected: bool,
    hanging_up: bool,
    input: Vec<u8>,
    escape: Escape,
    out: Vec<u8>,
    user: String,
    mail: Vec<Mail>,
    /// Pages visited before the current one.
    history: Vec<usize>,
    draft_to: String,
    draft_subject: String,
    draft_body: Vec<String>,
}

impl Default for MockService {
    fn default() -> Self {
        MockService {
            state: State::Username,
            connected: false,
            hanging_up: false,
            input: Vec::new(),
            escape: Escape::None,
            out: Vec::new(),
            user: String::new(),
            mail: starting_mail(),
            history: Vec::new(),
            draft_to: String::new(),
            draft_subject: String::new(),
            draft_body: Vec::new(),
        }
    }
}

impl Remote for MockService {
    fn answer(&mut self, number: &str) -> bool {
        // Mail survives between calls; everything else starts afresh.
        let mail = std::mem::take(&mut self.mail);
        *self = MockService {
            mail,
            connected: true,
            ..MockService::default()
        };
        // No clear: the modem's CONNECT stays on screen above the banner.
        self.line("");
        self.title("MOCK ONLINE SERVICE");
        self.line("Emulated by Game.comPLETE");
        self.line(&format!("Number dialled: {number}"));
        self.line("");
        self.line("Any name and password work.");
        self.line("");
        self.text("Username: ");
        true
    }

    fn receive(&mut self, byte: u8) {
        if !self.connected || self.hanging_up {
            return;
        }
        match self.escape {
            Escape::Esc => {
                self.escape = if byte == b'[' {
                    Escape::Csi
                } else {
                    Escape::None
                };
                return;
            }
            Escape::Csi => {
                if (0x40..=0x7E).contains(&byte) {
                    self.escape = Escape::None;
                }
                return;
            }
            Escape::None => {}
        }
        let echo = self.state != State::Password;
        match byte {
            0x1B => self.escape = Escape::Esc,
            b'\r' => {
                self.text("\r\n");
                let line = String::from_utf8_lossy(&std::mem::take(&mut self.input))
                    .trim()
                    .to_owned();
                self.submit(&line);
            }
            0x08 | 0x7F => {
                if self.input.pop().is_some() && echo {
                    self.text("\x08 \x08");
                }
            }
            0x20..=0x7E if self.input.len() < INPUT_LIMIT => {
                self.input.push(byte);
                if echo {
                    self.out.push(byte);
                }
            }
            _ => {}
        }
    }

    fn poll(&mut self, out: &mut Vec<u8>) -> bool {
        out.append(&mut self.out);
        if self.hanging_up {
            self.connected = false;
        }
        self.hanging_up
    }

    fn hang_up(&mut self) {
        self.connected = false;
        self.hanging_up = false;
        self.out.clear();
    }
}

impl MockService {
    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn mail(&self) -> &[Mail] {
        &self.mail
    }

    fn submit(&mut self, line: &str) {
        let choice = line.to_ascii_lowercase();
        match self.state.clone() {
            State::Username => {
                if line.is_empty() {
                    self.text("Username: ");
                } else {
                    self.user = line.chars().take(NAME_LIMIT).collect();
                    self.state = State::Password;
                    self.text("Password: ");
                }
            }
            State::Password => self.main_menu(),
            State::Main => match choice.as_str() {
                "1" | "m" | "mail" => self.mail_list(),
                "2" | "w" | "web" => self.web(0),
                "3" | "n" | "news" => self.news(),
                "4" | "h" | "help" | "?" => self.help(),
                "0" | "bye" | "off" | "q" => self.log_off(),
                _ => self.text("Choose 0-4: "),
            },
            State::MailList => self.mail_list_choice(&choice),
            State::MailRead(i) => match choice.as_str() {
                "r" => {
                    self.draft_to = self.mail[i].from.clone();
                    self.draft_subject = reply_subject(&self.mail[i].subject);
                    self.compose_body();
                }
                "d" => {
                    self.mail.remove(i);
                    self.mail_list();
                }
                _ => self.mail_list(),
            },
            State::ComposeTo => {
                if line.is_empty() {
                    self.mail_list();
                } else {
                    self.draft_to = line.chars().take(NAME_LIMIT).collect();
                    self.state = State::ComposeSubject;
                    self.text("Subject: ");
                }
            }
            State::ComposeSubject => {
                self.draft_subject = line.chars().take(24).collect();
                self.compose_body();
            }
            State::ComposeBody => {
                if line == "." {
                    self.send_mail();
                } else if self.draft_body.len() < BODY_LINE_LIMIT {
                    self.draft_body.push(line.to_owned());
                } else {
                    self.line("The message is full. End it");
                    self.line("with a full stop.");
                }
            }
            State::MailSent | State::Help => {
                if self.state == State::MailSent {
                    self.mail_list();
                } else {
                    self.main_menu();
                }
            }
            State::Web(page) => self.web_choice(page, &choice),
            State::WebAddress(page) => self.web_address(page, &choice),
            State::News => match choice.parse::<usize>() {
                Ok(n) if (1..=NEWS.len()).contains(&n) => self.news_story(n - 1),
                _ if choice == "m" || choice.is_empty() => self.main_menu(),
                _ => self.text("Story # or M: "),
            },
            State::NewsStory => self.news(),
        }
    }

    /// A choice on the mail list: a message number, S to send or M for the menu.
    fn mail_list_choice(&mut self, choice: &str) {
        match choice {
            "s" => {
                self.state = State::ComposeTo;
                self.text("To: ");
            }
            "m" | "" => self.main_menu(),
            _ => match choice.parse::<usize>() {
                Ok(n) if (1..=self.mail.len()).contains(&n) => self.read_mail(n - 1),
                _ => self.text("Number, S or M: "),
            },
        }
    }

    /// A choice on web `page`: a link number, B for back, G to go to an
    /// address or M for the menu.
    fn web_choice(&mut self, page: usize, choice: &str) {
        match choice {
            "m" => self.main_menu(),
            "b" => match self.history.pop() {
                Some(previous) => self.web(previous),
                None => self.web(page),
            },
            "g" => {
                self.state = State::WebAddress(page);
                self.text("Address: ");
            }
            _ => match choice.parse::<usize>() {
                Ok(n) if (1..=PAGES[page].links.len()).contains(&n) => {
                    let target = PAGES[page].links[n - 1].1;
                    self.go(page, target);
                }
                _ => self.text("Link #, B, G or M: "),
            },
        }
    }

    /// An address typed on web `page`; a blank one shows the page again.
    fn web_address(&mut self, page: usize, choice: &str) {
        let address = choice
            .trim_start_matches("http://")
            .trim_start_matches("www.")
            .trim_end_matches('/')
            .to_owned();
        if address.is_empty() {
            self.web(page);
        } else {
            self.go(page, &address);
        }
    }

    fn main_menu(&mut self) {
        self.state = State::Main;
        self.text(CLEAR);
        self.title("MAIN MENU");
        self.line(&format!("Welcome, {}!", self.user));
        let unread = self.mail.iter().filter(|m| m.unread).count();
        self.line(&match unread {
            0 => "No new mail.".to_owned(),
            1 => "You have 1 new message.".to_owned(),
            n => format!("You have {n} new messages."),
        });
        self.line("");
        for item in ["1  Mail", "2  Web", "3  News", "4  Help", "0  Log off"] {
            self.line(&format!(" {item}"));
        }
        self.line("");
        self.text("Choice: ");
    }

    fn mail_list(&mut self) {
        self.state = State::MailList;
        self.text(CLEAR);
        self.title(&format!("MAIL ({})", self.mail.len()));
        if self.mail.is_empty() {
            self.line("Your mailbox is empty.");
        }
        let rows: Vec<String> = self
            .mail
            .iter()
            .enumerate()
            .take(9)
            .map(|(i, m)| {
                let from: String = m.from.chars().take(12).collect();
                let subject: String = m.subject.chars().take(WIDTH - 17).collect();
                let flag = if m.unread { '*' } else { ' ' };
                format!("{:>2}{flag}{from:<12} {subject}", i + 1)
            })
            .collect();
        for row in rows {
            self.line(&row);
        }
        self.line("");
        self.line("Number reads, S sends mail,");
        self.text("M main menu: ");
    }

    fn read_mail(&mut self, index: usize) {
        self.state = State::MailRead(index);
        self.mail[index].unread = false;
        let mail = self.mail[index].clone();
        self.text(CLEAR);
        self.title(&format!("MAIL {} OF {}", index + 1, self.mail.len()));
        self.line(&format!("From: {}", mail.from));
        self.line(&format!("Subj: {}", mail.subject));
        self.line(&"-".repeat(WIDTH));
        self.paragraph(&mail.body);
        self.line(&"-".repeat(WIDTH));
        self.text("R reply, D delete, Enter: ");
    }

    fn compose_body(&mut self) {
        self.state = State::ComposeBody;
        self.draft_body.clear();
        self.line("");
        self.line(&format!("To {}: {}", self.draft_to, self.draft_subject));
        self.line("Type your message. End it with");
        self.line("a line holding only a full stop.");
    }

    fn send_mail(&mut self) {
        let to = std::mem::take(&mut self.draft_to);
        let subject = std::mem::take(&mut self.draft_subject);
        let body = std::mem::take(&mut self.draft_body).join(" ");
        self.state = State::MailSent;
        self.line("");
        if self.mail.len() >= MAILBOX_LIMIT {
            self.line("Not sent: your mailbox is full.");
            self.line("Delete some mail first.");
        } else if to.eq_ignore_ascii_case(&self.user) {
            self.mail
                .push(Mail::new(&self.user.clone(), &subject, &body));
            self.line("Sent. It is in your mailbox.");
        } else {
            let reply = format!(
                "Thanks for your message! This is an automatic reply from {to}. You wrote: {body}"
            );
            self.mail
                .push(Mail::new(&to, &reply_subject(&subject), &reply));
            self.line(&format!("Sent to {to}."));
            self.line("A reply has arrived already.");
        }
        self.text("Press Enter: ");
    }

    fn go(&mut self, from: usize, address: &str) {
        match PAGES.iter().position(|p| p.address == address) {
            Some(target) => {
                self.history.push(from);
                self.web(target);
            }
            None => {
                self.line("");
                self.line(&format!("Cannot reach {address}"));
                self.line("This mock has no real internet.");
                self.state = State::Web(from);
                self.text("Link #, B, G or M: ");
            }
        }
    }

    fn web(&mut self, index: usize) {
        self.state = State::Web(index);
        let page = &PAGES[index];
        self.text(CLEAR);
        self.title(&format!("WEB  {}", page.title));
        self.line(&format!("mock://{}", page.address));
        self.line("");
        self.paragraph(page.body);
        self.line("");
        for (i, (label, _)) in page.links.iter().enumerate() {
            self.line(&format!(" [{}] {label}", i + 1));
        }
        self.line("");
        self.line("Link #, B back, G go to,");
        self.text("M main menu: ");
    }

    fn news(&mut self) {
        self.state = State::News;
        self.text(CLEAR);
        self.title("NEWS");
        for (i, (headline, _)) in NEWS.iter().enumerate() {
            self.line(&format!(" {}  {headline}", i + 1));
        }
        self.line("");
        self.text("Story #, M main menu: ");
    }

    fn news_story(&mut self, index: usize) {
        self.state = State::NewsStory;
        let (headline, story) = NEWS[index];
        self.text(CLEAR);
        self.title("NEWS");
        self.paragraph(headline);
        self.line("");
        self.paragraph(story);
        self.line("");
        self.text("Press Enter: ");
    }

    fn help(&mut self) {
        self.state = State::Help;
        self.text(CLEAR);
        self.title("HELP");
        self.paragraph(
            "Type a menu number and press return. The arrow buttons pan the \
             80-column screen. To hang up, use Exit: the cart sends +++ and \
             ATH to the modem.",
        );
        self.line("");
        self.text("Press Enter: ");
    }

    fn log_off(&mut self) {
        self.text(CLEAR);
        self.line(&format!("Goodbye, {}.", self.user));
        self.line("Thanks for calling!");
        self.hanging_up = true;
    }

    /// A full-width inverse title bar.
    fn title(&mut self, title: &str) {
        let bar = format!("{INVERSE} {title:<width$}{NORMAL}", width = WIDTH - 1);
        self.line(&bar);
    }

    fn paragraph(&mut self, text: &str) {
        for line in wrap(text, WIDTH) {
            self.line(&line);
        }
    }

    fn line(&mut self, text: &str) {
        self.text(text);
        self.text("\r\n");
    }

    fn text(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }
}

fn reply_subject(subject: &str) -> String {
    if subject.starts_with("Re: ") {
        subject.to_owned()
    } else {
        format!("Re: {subject}")
    }
}

/// Word-wraps `text` to lines of at most `width` characters.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut word = word.to_owned();
        while word.chars().count() > width {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            let rest = word.split_off(word.char_indices().nth(width).unwrap().0);
            lines.push(std::mem::replace(&mut word, rest));
        }
        let needed =
            current.chars().count() + usize::from(!current.is_empty()) + word.chars().count();
        if needed > width && !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(&word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call in progress, its banner already read.
    fn session() -> MockService {
        let mut service = MockService::default();
        assert!(service.answer("12"));
        service.poll(&mut Vec::new());
        service
    }

    fn send(service: &mut MockService, text: &str) -> String {
        for &b in text.as_bytes() {
            service.receive(b);
        }
        let mut out = Vec::new();
        service.poll(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Visible text with escape sequences removed.
    fn plain(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn logs_in_with_any_name_and_password() {
        let mut service = MockService::default();
        service.answer("12");
        let mut banner = Vec::new();
        service.poll(&mut banner);
        assert!(String::from_utf8_lossy(&banner).ends_with("Username: "));
        assert_eq!(send(&mut service, "ann\r"), "ann\r\nPassword: ");
        // The password is not echoed.
        let menu = send(&mut service, "tiger\r");
        assert!(!menu.contains("tiger"));
        assert!(plain(&menu).contains("Welcome, ann!"));
        assert!(plain(&menu).contains("You have 2 new messages."));
    }

    #[test]
    fn every_line_fits_the_visible_width() {
        let mut service = session();
        let mut all = String::new();
        for input in [
            "someone\r",
            "x\r",
            "1\r",
            "1\r",
            "\r",
            "2\r",
            "1\r",
            "b\r",
            "4\r",
            "m\r",
            "3\r",
            "2\r",
            "\r",
            "m\r",
            "4\r",
            "\r",
        ] {
            all.push_str(&send(&mut service, input));
        }
        for line in plain(&all).split("\r\n") {
            assert!(line.chars().count() <= WIDTH, "too wide: {line:?}");
        }
    }

    #[test]
    fn mail_can_be_read_sent_and_replied_to() {
        let mut service = session();
        send(&mut service, "ann\rpw\r");
        let list = plain(&send(&mut service, "1\r"));
        assert!(list.contains(" 1*Service Desk"));
        let read = plain(&send(&mut service, "2\r"));
        assert!(read.contains("From: Pen Pal"));
        assert!(!service.mail()[1].unread);
        send(&mut service, "r\r");
        send(&mut service, "Playing Sonic Jam\r.\r");
        assert_eq!(service.mail().len(), 3);
        assert_eq!(service.mail()[2].from, "Pen Pal");
        assert_eq!(service.mail()[2].subject, "Re: Greetings");
        // Mail to yourself lands in your own mailbox.
        send(&mut service, "\rs\rANN\rnote\rremember the milk\r.\r");
        assert_eq!(service.mail()[3].from, "ann");
        assert_eq!(service.mail()[3].body, "remember the milk");
    }

    #[test]
    fn web_links_back_and_unknown_addresses() {
        let mut service = session();
        send(&mut service, "ann\rpw\r");
        assert!(plain(&send(&mut service, "2\r")).contains("mock://home"));
        assert!(plain(&send(&mut service, "3\r")).contains("mock://weather"));
        assert!(plain(&send(&mut service, "b\r")).contains("mock://home"));
        let missing = plain(&send(&mut service, "g\rwww.example.com\r"));
        assert!(missing.contains("Cannot reach example.com"));
        assert!(plain(&send(&mut service, "g\rabout\r")).contains("mock://about"));
    }

    #[test]
    fn backspace_and_arrow_keys() {
        let mut service = session();
        assert_eq!(send(&mut service, "anx\x08"), "anx\x08 \x08");
        // An arrow key's escape sequence is ignored.
        assert_eq!(send(&mut service, "\x1b[Dn\r"), "n\r\nPassword: ");
        assert_eq!(service.user(), "ann");
    }

    #[test]
    fn log_off_hangs_up_after_saying_goodbye() {
        let mut service = session();
        send(&mut service, "ann\rpw\r0\r");
        let mut out = Vec::new();
        assert!(service.poll(&mut out));
        assert!(!service.connected());
        // Mail persists into the next call.
        service.answer("34");
        assert_eq!(service.mail().len(), 2);
    }

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
        assert_eq!(wrap("abcdefgh", 3), vec!["abc", "def", "gh"]);
    }

    #[test]
    fn drafts_and_the_mailbox_are_capped() {
        let mut service = session();
        send(&mut service, "ann\rpw\r1\r");
        let start = service.mail().len();
        // A long message keeps only the first lines and says so.
        send(&mut service, "s\rbob\rlong\r");
        let mut said_full = false;
        for _ in 0..BODY_LINE_LIMIT + 5 {
            said_full |= plain(&send(&mut service, "x\r")).contains("message is full");
        }
        assert!(said_full);
        send(&mut service, ".\r\r");
        assert_eq!(service.mail().len(), start + 1);
        let words = service.mail().last().unwrap().body.matches(" x").count();
        assert!(words <= BODY_LINE_LIMIT, "{words}");
        // Fill the mailbox, then one more is refused.
        while service.mail().len() < MAILBOX_LIMIT {
            send(&mut service, "s\rbob\rhi\rhello\r.\r\r");
        }
        let refused = plain(&send(&mut service, "s\rbob\rhi\rhello\r.\r"));
        assert!(refused.contains("mailbox is full"), "{refused}");
        assert_eq!(service.mail().len(), MAILBOX_LIMIT);
    }
}
