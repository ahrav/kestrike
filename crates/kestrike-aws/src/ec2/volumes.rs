//! `Volumes` reads volumes through `DescribeVolumes` and
//! `DescribeVolumeStatus`. Each read sends its requests under one deadline,
//! the client's `Service::deadline` after the read starts, with no retry.
//!
//! - `attachments` is one `DescribeVolumes` request for one volume ID. The
//!   listing preserves reply order and includes records in every attachment
//!   state. An entry is the record's `instanceId` text as the reply holds
//!   it, and the empty string when the record holds no `instanceId`,
//!   several, one with child elements, or one leaf `instanceId` beside
//!   non-whitespace text in the record; `attachments::check` reads the
//!   empty string as foreign. An empty `attachmentSet` lists no record only
//!   where the volume's `status` reads a documented state other than
//!   `in-use`. An `in-use` volume holds an attachment, so an empty set beside
//!   `in-use` lists one empty entry, an attachment whose instance cannot be
//!   read, and an empty set beside an undocumented state or beside no
//!   `status` gives `Unlisted`. A call fault, any reply but
//!   an HTTP 200 that parses as one `DescribeVolumesResponse`, a reply with a
//!   continuation token, and a `volumeSet` other than exactly the requested
//!   volume with one `attachmentSet` each give `Unlisted`.
//! - `volumes`, on a `Volumes` built with `for_zone`, lists every volume of the
//!   zone through `DescribeVolumes`, for each volume's state and attachment
//!   records, then through `DescribeVolumeStatus`, for its status, both
//!   filtered to the zone and paged by `ZoneListing`. A listing that reads
//!   `Unlisted` keeps, for `VolumeSource::sighted`, the attachment entries of
//!   each row whose volume ID and attachment set it read ahead of its
//!   refusal, an `in-use` row with no attachment record as one empty entry.
//!   A row that names another availability zone makes the view `Unlisted`:
//!   a volume row or a status row that holds an `availabilityZone` field
//!   whose text is not exactly the listing's name
//!   (`ZoneListing::check_row`). The check stands behind the row's
//!   sighting, as each check that can refuse the listing does, and the
//!   adapter holds the row as `Refusal::Row`, with its action, its place
//!   in reply order and the volume ID it holds, as it holds any row it
//!   refuses. Each request
//!   is filtered by the zone's name, so such a row is the one sign a reply
//!   gives that it is not the zone's listing. The zone loop reads a
//!   volume's attachment as absent from a whole listing that omits the
//!   volume (`zone_loop::plan`), and a reply that holds another zone's rows
//!   where the zone's own should stand would read as such a listing; as
//!   `Unlisted` it is no answer, and the loop takes no absence from it. A
//!   row with no `availabilityZone` field lists: an omitted field shows
//!   nothing against the filter. For as long as a reply holds a row that
//!   names another zone the zone has no listing, as when the control plane
//!   is unavailable. The check reads the rows a reply holds: a reply that
//!   omits a volume and holds no row of another zone lists whole.
//!   The zone filter
//!   selects the account's volumes of every workload, so the page bound
//!   covers all of them. The loop judges the volumes its records name. On an
//!   observation call that can reach a loss decision it also reads the store
//!   record of each other listed volume that reads impaired, lost or
//!   unvalued, one read per such volume and call (OBSERVE-ORDER in
//!   `zone_loop::observe`); this adapter issues none of those reads.
//!   The view holds the volumes in `DescribeVolumes` order, with the states,
//!   statuses and attachment entries as the replies give them. Each row
//!   also holds the volume's capacity, its `size` in GiB as units of
//!   `storage::IO_UNIT` bytes, and what its `LAYOUT_TAG` tag shows: the
//!   layout the tag states, which the loop holds a created replacement to
//!   (LAYOUT-LISTED in `failover::records`), or that no row of the volume
//!   holds an item under `LAYOUT_TAG` or an unreadable item. No create of
//!   `VolumeActions` makes such a volume, since `create` sends the tag with
//!   its request. An item of a row's `tagSet` is readable when
//!   whitespace is the only text outside its fields, it holds one
//!   non-empty key as text and each of its fields holds text alone. A
//!   row states a layout when exactly one of its items is under
//!   the key `LAYOUT_TAG`, that item is readable and its value is the
//!   text `VolumeActions` writes for a layout; a row with no such item,
//!   with several, with another value or with that item's `value` field
//!   absent or repeated states none. An unreadable item
//!   can hide a layout tag, so a view lists a volume with no stated
//!   layout in every row when one of its rows holds such an item. The
//!   listing compares layout readings within each volume. A row reads as
//!   what it states, a layout or none, when all its items are readable
//!   or a readable item is under `LAYOUT_TAG`. A row with an unreadable
//!   item and no readable item under `LAYOUT_TAG` has no reading. Two
//!   differing readings of one volume make the view `Unlisted`, so a
//!   volume lists with a stated layout only where every row of it states
//!   that layout. A volume the status listing leaves out reads
//!   `insufficient-data`, which the loop's volume memory treats as no
//!   value, and so does a status whose text is outside the documented
//!   values, one in another letter case or with a space at its edge
//!   included: the listing keeps that row and every other, since a volume
//!   with no value reads neither available nor lost by its status. The
//!   status of a volume the volume listing leaves out is dropped. A volume
//!   row repeated with the same state, the same capacity, the same stated
//!   layout and the same attachment entries, in any order, lists again in
//!   reply order, and a status repeated with the same value counts once. A
//!   volume ID that `VolumeId` refuses, a state outside the documented
//!   values, a status that is absent or blank, a
//!   `size` that is absent or is no decimal number of 1 to 4,294,967,295
//!   written without sign or leading zero, a `tagSet` that is present and
//!   is no set of items, and two differing rows or two differing statuses
//!   for one volume make the view `Unlisted`, as does any page failure. A
//!   zone other than the listing's is `Unlisted` before any request. When
//!   a zone listing returns `Unlisted`, the adapter holds its first failure
//!   as a `Refusal` (`Volumes::refused`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use kestrike::failover::attachments::{ControlPlane, Unlisted};
use kestrike::failover::loss::ListedLayout;
use kestrike::failover::records::{Layout, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::takeover::LISTING_BOUND_US;
use kestrike::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use kestrike::failover::zone_loop::sources::{ListedVolume, VolumeSource};
use kestrike::storage::IO_UNIT;

use crate::client::Client;
use crate::clock::{Clock, SystemClock};
use crate::ec2::actions::{LAYOUT_TAG, tagged_layout};
use crate::ec2::pages::{Describe, Refusal, ZoneListing};
use crate::ec2::query::{self, next_token};
use crate::ec2::xml::Element;
use crate::wire::Wire;

const DESCRIBE_VOLUMES: &str = "DescribeVolumes";

/// A zone read asks `DescribeVolumes` for at most 100 volumes a page, a
/// fifth of the API's 500. A volume record carries up to 50 tags, and a
/// page of 100 volumes with 50 tags each, 128-character keys and
/// 256-character values, is about 2.2 MB when each tag character takes
/// one byte of the reply, inside `EC2.body_cap` of 4 MiB. The cap counts
/// the reply's bytes. A multibyte character takes up to four bytes, and
/// `&` takes five as `&amp;`. Tag text of such characters can make a
/// full page pass the cap, and that read is `Unlisted`.
const ZONE_VOLUMES: Describe = Describe {
    action: DESCRIBE_VOLUMES,
    set: "volumeSet",
    id: "volumeId",
    params: &[],
    per_page: "100",
};

/// `DescribeVolumeStatus` returns at most 1,000 statuses a page.
const ZONE_STATUSES: Describe = Describe {
    action: "DescribeVolumeStatus",
    set: "volumeStatusSet",
    id: "volumeId",
    params: &[],
    per_page: "1000",
};

/// The EC2 volume reads: `ControlPlane::attachments` for one volume, and
/// `VolumeSource::volumes` for the zone of a `ZoneListing`, each complete
/// or `Unlisted`.
///
/// The zone listing covers the cache volumes when they are volumes the
/// account creates itself. EC2 omits from list calls the volumes an AWS
/// service manages for the account while the account hides managed
/// resources, so such a volume is outside the view.
///
/// `Z` is `()` for the one-volume attachment listing alone, and
/// `ZoneListing` for an adapter that also implements `VolumeSource`.
pub struct Volumes<W, C = SystemClock, Z = ()> {
    client: Client<W, C>,
    listing: Z,
    /// The attachment sightings of the last zone listing that read `Unlisted` (`VolumeSource::sighted`).
    sighted: Vec<(VolumeId, Vec<String>)>,
    /// When a zone listing returns `Unlisted`, `refused` holds its first failure until the next zone listing
    /// starts.
    refused: Option<Refusal>,
}

impl<W: Wire, C: Clock> Volumes<W, C> {
    /// `None` unless `client` signs for the EC2 service.
    pub fn new(client: Client<W, C>) -> Option<Self> {
        client.is_ec2().then_some(Self {
            client,
            listing: (),
            sighted: Vec::new(),
            refused: None,
        })
    }

    /// The adapter that also lists `listing`'s zone, `None` unless the
    /// zone's name extends the client's region name in the shape of an AWS
    /// zone name. The check reads names only; it does not show that the
    /// account has the zone.
    pub fn for_zone(self, listing: ZoneListing) -> Option<Volumes<W, C, ZoneListing>> {
        listing.served_by(&self.client).then(|| Volumes {
            client: self.client,
            listing,
            sighted: Vec::new(),
            refused: None,
        })
    }
}

impl<W: Wire, C: Clock> ControlPlane for Volumes<W, C> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let deadline = Instant::now() + Duration::from_micros(LISTING_BOUND_US);
        one_volume(&mut self.client, volume, deadline, held_entries)
    }
}

impl<W: Wire, C: Clock> ControlPlane for Volumes<W, C, ZoneListing> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let deadline = self.client.deadline_from_now();
        one_volume(&mut self.client, volume, deadline, held_entries)
    }
}

impl<W: Wire, C: Clock> VolumeSource for Volumes<W, C, ZoneListing> {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.sighted.clear();
        self.refused = None;
        let mut sighted = Vec::new();
        self.zone_listing(zone, &mut sighted).map_err(|refusal| {
            self.sighted = sighted;
            self.refused = Some(refusal);
            Unlisted
        })
    }

    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        std::mem::take(&mut self.sighted)
    }
}

impl<W: Wire, C: Clock> Volumes<W, C, ZoneListing> {
    /// `refused()` returns the first failure from the last `VolumeSource::volumes` call if that call returned
    /// `Unlisted`, and `None` otherwise.
    pub fn refused(&self) -> Option<&Refusal> {
        self.refused.as_ref()
    }

    /// The zone listing of `VolumeSource::volumes`. Each row whose volume ID and attachment set read adds its
    /// sighting to `sighted` as it is read, ahead of every check that can refuse the listing: an `in-use` row with
    /// no attachment record adds one empty entry, and a row of another state with none adds no sighting.
    fn zone_listing(
        &mut self,
        zone: Zone,
        sighted: &mut Vec<(VolumeId, Vec<String>)>,
    ) -> Result<Vec<ListedVolume>, Refusal> {
        self.listing.check(zone)?;
        let deadline = self.client.deadline_from_now();
        let mut listed: Vec<(VolumeId, Row)> = Vec::new();
        let mut rows = BTreeMap::new();
        let mut stated = BTreeMap::new();
        self.listing
            .read(&mut self.client, &ZONE_VOLUMES, deadline, |item| {
                let volume = volume_id(item)?;
                let state = item.text_of("status").and_then(volume_state);
                let entries = attachment_entries(item);
                let unread = state == Some(ListedVolumeState::InUse)
                    && !matches!(&entries, Ok(entries) if !entries.is_empty());
                match (&entries, unread) {
                    (_, true) => sighted.push((volume, vec![String::new()])),
                    (Ok(entries), false) if !entries.is_empty() => {
                        sighted.push((volume, entries.clone()));
                    }
                    _ => {}
                }
                self.listing.check_row(item)?;
                let row = Row {
                    state: state.ok_or(Unlisted)?,
                    attachments: entries?,
                    units: capacity(item)?,
                    tags: stated_layout(item)?,
                };
                let prior = rows.insert(volume, listed.len());
                let moved = prior.is_some_and(|prior| !same_row(&listed[prior].1, &row));
                let restated = row.tags.reading.is_some_and(|layout| {
                    (stated.insert(volume, layout)).is_some_and(|first| first != layout)
                });
                if moved || restated {
                    return Err(Unlisted);
                }
                listed.push((volume, row));
                Ok(())
            })?;
        let mut statuses = BTreeMap::new();
        self.listing
            .read(&mut self.client, &ZONE_STATUSES, deadline, |item| {
                let volume = volume_id(item)?;
                self.listing.check_row(item)?;
                let reported = item
                    .child("volumeStatus")
                    .and_then(|info| info.text_of("status"));
                let status = reported.and_then(volume_status).ok_or(Unlisted)?;
                match statuses.insert(volume, status) {
                    Some(prior) if prior != status => Err(Unlisted),
                    _ => Ok(()),
                }
            })?;
        let volumes = |shows: fn(&Tags) -> bool| -> BTreeSet<VolumeId> {
            let rows = listed.iter().filter(|(_, row)| shows(&row.tags));
            rows.map(|(volume, _)| *volume).collect()
        };
        let tagged = volumes(|tags| tags.tagged);
        let unread = volumes(|tags| tags.unread);
        Ok(listed
            .into_iter()
            .map(|(volume, row)| {
                let status = statuses.get(&volume).copied();
                let stated = (row.tags.reading.flatten()).filter(|_| !unread.contains(&volume));
                ListedVolume {
                    volume,
                    condition: VolumeCondition {
                        state: row.state,
                        status: status.unwrap_or(VolumeStatus::InsufficientData),
                    },
                    attachments: row.attachments,
                    units: row.units,
                    layout: tagged.contains(&volume).then_some(stated),
                }
            })
            .collect())
    }
}

/// A volume's state, attachment entries, capacity and stated layout, as
/// one row of a zone listing.
struct Row {
    state: ListedVolumeState,
    attachments: Vec<String>,
    units: u64,
    tags: Tags,
}

/// What one row's `tagSet` shows of its volume's layout.
struct Tags {
    /// `Some(Some(layout))` means the row states `layout`, `Some(None)`
    /// that it states none, and `None` that its layout is unknown. The
    /// listing compares the `Some` readings of one volume.
    reading: Option<Option<Layout>>,
    /// Whether the row holds an unreadable item.
    unread: bool,
    /// Whether the row holds a layout item or an unreadable one.
    tagged: bool,
}

fn same_row(first: &Row, second: &Row) -> bool {
    (first.state, first.units) == (second.state, second.units)
        && sorted(&first.attachments) == sorted(&second.attachments)
}

fn sorted(entries: &[String]) -> Vec<&String> {
    let mut entries: Vec<&String> = entries.iter().collect();
    entries.sort_unstable();
    entries
}

/// Sends one `DescribeVolumes` request for `volume`. `one_volume` calls
/// `read` only when the exchange succeeds, the reply is the last page, and
/// `volumeSet` contains exactly one item whose `volumeId` matches `volume`.
/// Otherwise, `one_volume` returns `Unlisted`.
pub(crate) fn one_volume<W: Wire, C: Clock, T>(
    client: &mut Client<W, C>,
    volume: &VolumeId,
    deadline: Instant,
    read: impl FnOnce(&Element) -> Result<T, Unlisted>,
) -> Result<T, Unlisted> {
    let params = [("VolumeId.1", volume.as_str())];
    let document = query::exchange(client, DESCRIBE_VOLUMES, &params, deadline)?;
    if next_token(&document)?.is_some() {
        return Err(Unlisted);
    }
    let [listed] = document.items("volumeSet").ok_or(Unlisted)? else {
        return Err(Unlisted);
    };
    if listed.text_of("volumeId") != Some(volume.as_str()) {
        return Err(Unlisted);
    }
    read(listed)
}

/// The attachment entries of a one-volume listing, which lists an empty
/// `attachmentSet` as no record only beside a `status` that reads a
/// documented state other than `in-use`. Beside `in-use` the volume holds an
/// attachment the reply leaves out, which lists as one empty entry, the entry
/// of a record whose instance cannot be read. Beside any other `status`, or
/// none, the reply is `Unlisted`.
fn held_entries(volume: &Element) -> Result<Vec<String>, Unlisted> {
    let entries = attachment_entries(volume)?;
    if !entries.is_empty() {
        return Ok(entries);
    }
    match volume.text_of("status").and_then(volume_state) {
        Some(ListedVolumeState::InUse) => Ok(vec![String::new()]),
        Some(_) => Ok(entries),
        None => Err(Unlisted),
    }
}

fn attachment_entries(volume: &Element) -> Result<Vec<String>, Unlisted> {
    let records = volume.items("attachmentSet").ok_or(Unlisted)?;
    Ok(records
        .iter()
        .map(|record| record.text_of("instanceId").unwrap_or_default().to_owned())
        .collect())
}

/// The volume's capacity in units of `IO_UNIT` bytes, from its `size` in
/// GiB: a decimal number of 1 to `u32::MAX` written without sign or leading
/// zero. Any other `size`, an absent one included, is `Unlisted`.
fn capacity(volume: &Element) -> Result<u64, Unlisted> {
    let size = volume.text_of("size").ok_or(Unlisted)?;
    let gib = size.parse::<u32>().ok().filter(|gib| *gib > 0);
    let gib = gib.filter(|gib| gib.to_string() == size).ok_or(Unlisted)?;
    Ok((u64::from(gib) << 30) / IO_UNIT as u64)
}

/// An item of the row's `tagSet` is readable when whitespace is the only
/// text outside its fields, it holds one non-empty key as text and each
/// of its fields holds text alone. A layout item is
/// one whose single key is the text `LAYOUT_TAG`. The row states a layout
/// when it holds exactly one layout item, that item is readable and its
/// value is a layout's tag text.
/// A row whose readable layout item has no `value` field or more than
/// one reads as stating none.
/// A row reads as the layout or absence it
/// states when all its items are readable or a layout item is readable;
/// a row with no `tagSet` reads as stating none. Any other row's layout
/// is unknown, since an unreadable item can be its layout tag. A `tagSet`
/// that is no set of items is `Unlisted`.
fn stated_layout(volume: &Element) -> Result<Tags, Unlisted> {
    fn key(tag: &Element) -> Option<&str> {
        let mut keys = tag.children.iter().filter(|field| field.name == "key");
        let (Some(key), None) = (keys.next(), keys.next()) else {
            return None;
        };
        key.leaf_text().filter(|key| !key.is_empty())
    }
    if !volume.children.iter().any(|child| child.name == "tagSet") {
        return Ok(Tags {
            reading: Some(None),
            unread: false,
            tagged: false,
        });
    }
    let tags = volume.items("tagSet").ok_or(Unlisted)?;
    let flat = |tag: &Element| {
        let fields = tag.elements();
        fields.is_some_and(|fields| fields.iter().all(|field| field.children.is_empty()))
    };
    let unread = !tags.iter().all(|tag| key(tag).is_some() && flat(tag));
    let layouts: Vec<&Element> = (tags.iter())
        .filter(|tag| key(tag) == Some(LAYOUT_TAG))
        .collect();
    let layout = match layouts[..] {
        [tag] => tag.text_of("value").and_then(tagged_layout),
        _ => None,
    };
    let settled = !unread || layouts.iter().any(|tag| flat(tag));
    Ok(Tags {
        reading: settled.then_some(layout),
        unread,
        tagged: unread || !layouts.is_empty(),
    })
}

pub(crate) fn listed_layout(volume: &Element) -> Result<ListedLayout, Unlisted> {
    let units = capacity(volume)?;
    let tags = stated_layout(volume)?;
    let layout = (tags.reading.flatten()).filter(|_| !tags.unread);
    Ok(ListedLayout { units, layout })
}

fn volume_id(item: &Element) -> Result<VolumeId, Unlisted> {
    item.text_of("volumeId")
        .and_then(VolumeId::new)
        .ok_or(Unlisted)
}

fn volume_state(text: &str) -> Option<ListedVolumeState> {
    Some(match text {
        "creating" => ListedVolumeState::Creating,
        "available" => ListedVolumeState::Available,
        "in-use" => ListedVolumeState::InUse,
        "deleting" => ListedVolumeState::Deleting,
        "deleted" => ListedVolumeState::Deleted,
        "error" => ListedVolumeState::Error,
        _ => return None,
    })
}

/// The status `text` states, `None` for a blank text. `insufficient-data`
/// and every text outside the other documented words read as no value.
fn volume_status(text: &str) -> Option<VolumeStatus> {
    Some(match text {
        "ok" => VolumeStatus::Ok,
        "warning" => VolumeStatus::Warning,
        "impaired" => VolumeStatus::Impaired,
        blank if blank.trim().is_empty() => return None,
        _ => VolumeStatus::InsufficientData,
    })
}

#[cfg(test)]
#[path = "volumes_tests.rs"]
mod tests;
