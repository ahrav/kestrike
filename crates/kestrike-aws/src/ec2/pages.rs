//! A zone read lists every page of one describe action filtered to one
//! availability zone, or gives `Unlisted`.
//!
//! - Each page is one `exchange` request under the read's one deadline:
//!   each page's wire wait ends by that deadline plus the wire's slack, and
//!   a later page gets the time earlier pages, and the decoding of their
//!   replies, left. Decoding the last reply and joining the pages run after
//!   the last wire wait.
//! - The read follows each page's continuation token, at most
//!   `ZoneListing`'s page bound pages per describe action. A token past the
//!   bound and a token the read already followed give `Unlisted`, so no page
//!   is sent twice.
//! - A failure of any page makes the whole read `Unlisted`: the caller keeps
//!   the items it was handed only when every page arrived. A page may hold
//!   no item and still carry a token.
//! - A failed zone read returns the [`Refusal`] that identifies its first
//!   failure: the call's fault, the reply's status and error code, a reply
//!   outside the shape the read accepts, the page bound, or the item its
//!   caller refused. The adapters keep it and return `Unlisted`.

use std::fmt;
use std::num::NonZeroU16;
use std::time::Instant;

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::config::ZoneBounds;

use crate::client::{Client, Fault, once_more};
use crate::clock::Clock;
use crate::ec2::query::{self, next_token};
use crate::ec2::xml::Element;
use crate::wire::{Reply, Wire};

/// The most bytes of one text of a reply that a refusal holds.
const TEXT_MAX: usize = 64;

/// Whether a refusal may hold `text`. A reply is outside text, and a
/// refusal's line is printed, so it holds a text of 1 to `TEXT_MAX` ASCII
/// letters, digits and `mark`s and no other.
fn printable(text: &str, mark: u8) -> bool {
    (1..=TEXT_MAX).contains(&text.len())
        && (text.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == mark)
}

/// The first failure of a zone read that gave `Unlisted`. The failed page is
/// the read's last request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The listing rejects a zone mismatch before the first request.
    Zone,
    /// A page's call ended before a complete reply arrived. The fault holds
    /// the action, the stage the call reached and the error kind.
    Call(Fault),
    /// A page's reply carried a status other than 200. `code` holds the EC2
    /// error code of its body when that code is at most `TEXT_MAX` ASCII
    /// letters, digits and periods.
    Status {
        action: &'static str,
        status: u16,
        code: Option<String>,
    },
    /// A page answered HTTP 200 outside the shape the read accepts: one
    /// document of the action that holds the set of items and at most one
    /// well-formed continuation token, each token followed once.
    Reply { action: &'static str },
    /// The action held a further page behind the listing's bound of `pages`
    /// pages.
    Pages { action: &'static str, pages: u16 },
    /// The caller refused an item of the action's replies. `item` is its
    /// place in reply order, counted from 1. A caller refuses a row outside
    /// the values it reads, a volume row, a volume status row or an
    /// instance status row whose zone field is present and is not the
    /// listing's name (`check_row`), and a row that differs from an earlier
    /// row of the same volume or instance. `id` holds the row's volume ID or
    /// instance ID when the row holds one, of at most `TEXT_MAX` ASCII
    /// letters, digits and hyphens.
    Row {
        action: &'static str,
        item: usize,
        id: Option<String>,
    },
}

impl Refusal {
    /// The refusal of a `reply` that `query::document` gave `None` for.
    fn of_reply(action: &'static str, reply: &Reply) -> Self {
        if reply.status == 200 {
            return Self::Reply { action };
        }
        Self::Status {
            action,
            status: reply.status,
            code: query::error_code(&reply.body).filter(|code| printable(code, b'.')),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zone => f.write_str("the read named a zone other than the listing's"),
            Self::Call(fault) => write!(f, "{fault}"),
            Self::Status {
                action,
                status,
                code: Some(code),
            } => write!(f, "{action} answered HTTP {status} with the code {code}"),
            Self::Status {
                action,
                status,
                code: None,
            } => write!(f, "{action} answered HTTP {status} with no error code"),
            Self::Reply { action } => write!(
                f,
                "{action} answered HTTP 200 with a reply the listing cannot use"
            ),
            Self::Pages { action, pages } => {
                write!(
                    f,
                    "{action} holds a further page behind the page bound of {pages}"
                )
            }
            Self::Row { action, item, id } => {
                write!(
                    f,
                    "item {item} of {action} is a row the listing cannot read, or one that differs \
                     from an earlier row of its volume or instance"
                )?;
                match id {
                    Some(id) => write!(f, "; the row holds the ID {id}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// Whether `suffix`, the part of a zone name after its region name, has the
/// shape of an AWS zone: one lowercase letter for a standard zone, or `-`
/// and labels of lowercase letters and digits joined by single hyphens,
/// whose last label ends in a lowercase letter for a local zone, as in
/// `-bos-1a`, or whose last two labels are `wlz` and digits for a
/// wavelength zone, as in `-wl1-bos-wlz-1`. A local or wavelength network
/// border group name, such as `-bos-1` or `-wl1`, fails it.
fn zone_suffix(suffix: &str) -> bool {
    let Some(labels) = suffix.strip_prefix('-') else {
        return suffix.len() == 1 && suffix.bytes().all(|byte| byte.is_ascii_lowercase());
    };
    let labels: Vec<&str> = labels.split('-').collect();
    let readable = labels.iter().all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    });
    let local = labels
        .last()
        .is_some_and(|last| last.ends_with(|c: char| c.is_ascii_lowercase()));
    let wavelength = matches!(labels.as_slice(), [.., "wlz", last] if last.bytes().all(|byte| byte.is_ascii_digit()));
    readable && (local || wavelength)
}

/// Whether `client` signs for EC2 in a region whose name the zone name
/// `name` extends in the shape of an AWS zone name, as
/// `ZoneListing::served_by` states.
pub(crate) fn serves<W: Wire, C: Clock>(client: &Client<W, C>, name: &str) -> bool {
    let region = client.region();
    client.is_ec2()
        && region.ends_with(|c: char| c.is_ascii_digit())
        && name.strip_prefix(region).is_some_and(zone_suffix)
}

/// One describe action of a zone read: its name, the set its replies hold
/// the items in, the field of an item that holds its ID, its parameters
/// beside the zone filter, and the most items it returns a page.
pub(crate) struct Describe {
    pub(crate) action: &'static str,
    pub(crate) set: &'static str,
    pub(crate) id: &'static str,
    pub(crate) params: &'static [(&'static str, &'static str)],
    pub(crate) per_page: &'static str,
}

/// The zone a listing adapter reads, its availability-zone name, and its
/// page bound per describe action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneListing {
    zone: Zone,
    name: String,
    pages: NonZeroU16,
}

impl ZoneListing {
    /// The listing of the zone `bounds` configures, filtered by its validated
    /// availability-zone name, with at most `pages` pages for each describe
    /// action of a read.
    ///
    /// A describe action that needs more than `pages` pages reads
    /// `Unlisted`, so `pages` must cover every volume and every instance the
    /// account holds in the zone, of every workload. The adapters ask for at
    /// most 100 volumes a page of `DescribeVolumes`, 1,000 statuses a page
    /// of `DescribeVolumeStatus` and 1,000 instances a page of
    /// `DescribeInstanceStatus`, so the volume listing sets the bound, and
    /// the zone's volume count divided by 100 is a lower bound on `pages`:
    /// EC2 may return fewer items a page than it is asked for. Every page of
    /// a read also shares the client's one `Service::deadline`, which bounds
    /// the pages a read fetches in time, and each page must fit the client's
    /// `Service::body_cap`; the volume page size is sized for
    /// `config::EC2`'s cap.
    ///
    /// The caller must give the loop and its adapters `ZoneBounds` from one
    /// validated configuration, whose name is the exact EC2 zone name of
    /// the zone where the directory's hosts and volumes run, in the account
    /// the clients sign as. An adapter compares the zone number with the
    /// zone a read names and filters by this name, and the volume listing
    /// and the instance listing hold the zone field of each row to this
    /// name (`check_row`). A listing under another zone's name reads as a
    /// complete listing of that zone, empty for a name the account lacks.
    pub fn new(bounds: &ZoneBounds, pages: NonZeroU16) -> Self {
        Self {
            zone: bounds.config().zone,
            name: bounds.config().name.clone(),
            pages,
        }
    }

    /// Whether `client` signs for EC2 in a region whose name the zone's name
    /// extends in the shape of an AWS zone name; `zone_suffix` states the
    /// shape. An AWS region name ends in a digit. The check reads the two
    /// names only; a name of that shape that the account lacks still passes
    /// it. A client of another region would answer the zone filter with an
    /// empty listing.
    pub(crate) fn served_by<W: Wire, C: Clock>(&self, client: &Client<W, C>) -> bool {
        serves(client, &self.name)
    }

    /// [`Refusal::Zone`] for any zone but the configured one, before any
    /// request.
    pub(crate) fn check(&self, zone: Zone) -> Result<(), Refusal> {
        (zone == self.zone).then_some(()).ok_or(Refusal::Zone)
    }

    /// `Unlisted` for a row that names another availability zone: one that
    /// holds an `availabilityZone` field whose text is not exactly this
    /// listing's name. A row without the field passes: `read` filters each
    /// request by the name, and an omitted field shows nothing against the
    /// filter. `read` holds a row this check refuses as [`Refusal::Row`].
    pub(crate) fn check_row(&self, row: &Element) -> Result<(), Unlisted> {
        let mut zones = (row.children.iter()).filter(|field| field.name == "availabilityZone");
        let named = zones.all(|zone| zone.leaf_text() == Some(self.name.as_str()));
        named.then_some(()).ok_or(Unlisted)
    }

    /// Sends the pages of `describe` and hands each item of each page's set
    /// to `each`, in reply order.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] that ended the read. An item `each` refuses gives
    /// [`Refusal::Row`].
    pub(crate) fn read<W: Wire, C: Clock>(
        &self,
        client: &mut Client<W, C>,
        describe: &Describe,
        deadline: Instant,
        mut each: impl FnMut(&Element) -> Result<(), Unlisted>,
    ) -> Result<(), Refusal> {
        let action = describe.action;
        let mut followed: Vec<String> = Vec::new();
        let mut items = 0usize;
        loop {
            let mut params = vec![
                ("Filter.1.Name", "availability-zone"),
                ("Filter.1.Value.1", self.name.as_str()),
            ];
            params.extend_from_slice(describe.params);
            params.push(("MaxResults", describe.per_page));
            if let Some(token) = followed.last() {
                params.push(("NextToken", token));
            }
            let send = || query::send(client, action, &params, deadline);
            let reply = once_more(send, |fault| Some(*fault)).map_err(Refusal::Call)?;
            let page =
                query::document(&reply, action).ok_or_else(|| Refusal::of_reply(action, &reply))?;
            let set = page.items(describe.set).ok_or(Refusal::Reply { action })?;
            for item in set {
                items += 1;
                each(item).map_err(|Unlisted| Refusal::Row {
                    action,
                    item: items,
                    id: (item.text_of(describe.id))
                        .filter(|id| printable(id, b'-'))
                        .map(str::to_owned),
                })?;
            }
            let token = next_token(&page).map_err(|Unlisted| Refusal::Reply { action })?;
            let Some(token) = token else {
                return Ok(());
            };
            if followed.iter().any(|seen| seen == token) {
                return Err(Refusal::Reply { action });
            }
            let pages = self.pages.get();
            if followed.len() + 1 >= usize::from(pages) {
                return Err(Refusal::Pages { action, pages });
            }
            followed.push(token.to_owned());
        }
    }
}
