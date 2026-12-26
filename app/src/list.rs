//! The rows of the "Links and IDs" list and what happens to them, without the window: adding, what the lookup and the
//! download say about a row, and which rows a download takes.

use engine::error::PanoError;
use engine::job::{Looked, Outcome, Saved};
use engine::search::{self, Found};
use std::path::PathBuf;

/// What is known about a row's panorama.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// Not asked yet.
    Queued,
    /// Being asked now.
    Looking,
    Done,
    /// It cannot be had: not downloaded until asked again.
    Failed(PanoError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    /// What a download is given: an ID, a reference line, or a short link not opened yet.
    pub line: String,
    pub pano_id: Option<String>,
    /// Latitude and longitude.
    pub at: Option<(f64, f64)>,
    pub date: Option<String>,
    /// The small picture, as an address the page can show.
    pub thumb: Option<String>,
    pub look: Look,
    /// How the last download of it ended; `None` before one.
    pub result: Option<Result<Saved, PanoError>>,
}

impl Entry {
    /// A row for one item of a pasted text (`ids::pasted`), still to be looked up.
    fn pasted(line: String) -> Self {
        let pano_id = engine::ids::split_reference_line(&line).map(|(id, _)| id).or_else(|| engine::ids::from_input(&line).ok());
        Self { id: 0, line, pano_id, at: None, date: None, thumb: None, look: Look::Queued, result: None }
    }

    /// A row for a panorama the search found: the search already said what a lookup would ask.
    pub fn found(f: &Found) -> Self {
        Self { id: 0, line: f.line(), pano_id: Some(f.pano_id.clone()), at: f.at.map(|p| (p.lat, p.lng)), date: f.date.clone(), thumb: f.thumb.clone(), look: Look::Done, result: None }
    }

    /// "day · place" once known, else what was added.
    pub fn title(&self) -> String {
        let place = self.at.map(|(lat, lng)| format!("{lat:.6}, {lng:.6}"));
        let parts: Vec<String> = [self.date.clone(), place].into_iter().flatten().collect();
        if parts.is_empty() { self.line.clone() } else { parts.join("  ·  ") }
    }

    /// Under the title: the ID, unless the title already is the ID.
    pub fn subtitle(&self) -> Option<String> {
        self.pano_id.clone().filter(|id| *id != self.title())
    }

    pub fn saved(&self) -> Option<&Saved> {
        self.result.as_ref().and_then(|r| r.as_ref().ok())
    }

    /// A download takes it: it is not saved yet and nothing says it cannot be.
    pub fn wanted(&self) -> bool {
        self.saved().is_none() && !matches!(self.look, Look::Failed(_))
    }

    /// The larger picture of its small one: the search's own address in a bigger size, else made from the saved file,
    /// else asked of the service. `None` while nothing is known of the panorama.
    pub fn larger(&self) -> Option<Larger> {
        if let Some(address) = self.thumb.as_deref().filter(|t| t.starts_with("https://")) {
            return Some(Larger::Address(search::bigger_thumb(address)));
        }
        match self.saved() {
            Some(s) => Some(Larger::File(s.path.clone())),
            None => (self.look == Look::Done).then(|| Larger::Panorama(self.line.clone())),
        }
    }

    /// The same panorama as `other`.
    pub fn same(&self, other: &Entry) -> bool {
        self.line == other.line || (self.pano_id.is_some() && self.pano_id == other.pano_id)
    }

    /// What the viewer needs to show it before it is downloaded.
    pub fn as_found(&self) -> Option<Found> {
        let pano_id = self.pano_id.clone()?;
        let picture = engine::ids::split_reference_line(&self.line).map(|(_, picture)| picture);
        let at = self.at.map(|(lat, lng)| engine::area::Point { lat, lng });
        Some(Found { pano_id, at, date: self.date.clone(), thumb: None, picture, downloadable: true })
    }
}

/// Where the larger picture of a row comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Larger {
    /// An address the page can show as it is.
    Address(String),
    /// The saved file.
    File(PathBuf),
    /// Asked about the panorama of this line.
    Panorama(String),
}

/// The rows of a pasted text; empty when it names no panorama.
pub fn from_text(text: &str) -> Vec<Entry> {
    engine::ids::pasted(text).into_iter().map(Entry::pasted).collect()
}

/// Add the rows the list does not have yet, numbering them from `next`.
pub fn add(rows: &mut Vec<Entry>, next: &mut u64, new: Vec<Entry>) {
    for mut entry in new {
        if rows.iter().any(|r| r.same(&entry)) {
            continue;
        }
        entry.id = *next;
        *next += 1;
        rows.push(entry);
    }
}

/// Lay the answer of a lookup on its row. A row that turns out to name a panorama already in the list (a short link and
/// the ID it leads to) goes, unless `keep` says it is in a running download.
pub fn looked(rows: &mut Vec<Entry>, id: u64, answer: Result<Looked, PanoError>, picture: impl Fn(&[u8]) -> String, keep: bool) {
    let Some(at) = rows.iter().position(|r| r.id == id) else { return };
    match answer {
        Err(e) => rows[at].look = Look::Failed(e),
        Ok(l) => {
            if !keep && rows.iter().any(|r| r.id != id && r.pano_id.as_ref() == Some(&l.pano_id) && r.look == Look::Done) {
                rows.remove(at);
                return;
            }
            let row = &mut rows[at];
            row.line = l.line;
            row.pano_id = Some(l.pano_id);
            row.at = Some((l.lat, l.lng));
            row.date = l.date.map(written);
            row.thumb = l.thumb.map(|bytes| picture(&bytes));
            row.look = Look::Done;
        }
    }
}

/// The date of a metadata answer as the lists write it (day 0 = the answer has none).
fn written((year, month, day): (i32, u32, u32)) -> String {
    search::written_date(year.max(0) as u64, Some(month.into()), (day > 0).then_some(day.into()))
}

/// What a running download has finished that its rows do not say yet: `batch[i]` is the row of `outcomes[i]`.
pub fn news(rows: &[Entry], batch: &[u64], outcomes: &[Outcome]) -> Vec<(u64, Outcome)> {
    batch
        .iter()
        .zip(outcomes)
        .filter(|(id, o)| rows.iter().any(|r| r.id == **id && r.result.as_ref() != Some(&o.result)))
        .map(|(id, o)| (*id, o.clone()))
        .collect()
}

/// Lay one outcome on its row. Returns the file it saved, if it saved one.
pub fn finished(rows: &mut [Entry], id: u64, outcome: Outcome) -> Option<PathBuf> {
    let row = rows.iter_mut().find(|r| r.id == id)?;
    if let Some(pano_id) = outcome.pano_id {
        row.pano_id = Some(pano_id);
    }
    let path = outcome.result.as_ref().ok().map(|saved| {
        row.at = Some((saved.lat, saved.lng));
        row.date = saved.date.map(written).or_else(|| row.date.take());
        saved.path.clone()
    });
    row.result = Some(outcome.result);
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::error::ErrKind;

    const A: &str = "RcPiEWb07a5ra53LwnqMfA";
    const B: &str = "My-1UvpeAVsH8LPRYRmXng";

    fn list(text: &str) -> (Vec<Entry>, u64) {
        let (mut rows, mut next) = (Vec::new(), 0);
        add(&mut rows, &mut next, from_text(text));
        (rows, next)
    }

    fn answer(id: &str) -> Looked {
        Looked { line: id.to_owned(), pano_id: id.to_owned(), lat: 1.5, lng: 2.5, date: Some((2019, 4, 0)), thumb: Some(vec![1, 2]) }
    }

    fn saved() -> Saved {
        Saved { path: PathBuf::from("a.jpg"), width: 8, height: 4, bytes: 9, lat: 1.5, lng: 2.5, date: Some((2019, 4, 6)) }
    }

    #[test]
    fn a_panorama_is_in_the_list_once() {
        let (mut rows, mut next) = list(&format!("{A} {B}"));
        add(&mut rows, &mut next, from_text(&format!("https://www.google.com/maps/@?api=1&map_action=pano&pano={A}")));
        assert_eq!(rows.iter().map(|r| (r.id, r.line.as_str())).collect::<Vec<_>>(), vec![(0, A), (1, B)]);
        let found = Found { pano_id: B.to_owned(), at: None, date: None, thumb: None, picture: None, downloadable: true };
        add(&mut rows, &mut next, vec![Entry::found(&found)]);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_lookup_names_the_row_and_a_short_link_to_a_known_panorama_goes() {
        let short = "https://maps.app.goo.gl/AbCdEf";
        let (mut rows, _) = list(&format!("{A} {short}"));
        assert_eq!((rows[0].title(), rows[0].subtitle()), (A.to_owned(), None));
        looked(&mut rows, 0, Ok(answer(A)), |b| format!("{} bytes", b.len()), false);
        assert_eq!(rows[0].title(), "2019-04  ·  1.500000, 2.500000");
        assert_eq!((rows[0].subtitle().as_deref(), rows[0].thumb.as_deref()), (Some(A), Some("2 bytes")));
        looked(&mut rows, 1, Ok(answer(A)), |_| String::new(), false);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn the_larger_picture_comes_from_the_address_the_file_or_the_service() {
        let (mut rows, _) = list(A);
        assert_eq!(rows[0].larger(), None, "nothing is known yet");
        looked(&mut rows, 0, Ok(answer(A)), |_| "data:small".to_owned(), false);
        assert_eq!(rows[0].larger(), Some(Larger::Panorama(A.to_owned())));
        rows[0].result = Some(Ok(saved()));
        assert_eq!(rows[0].larger(), Some(Larger::File(PathBuf::from("a.jpg"))));
        rows[0].thumb = Some("https://x/thumbnail?a=1&w=100&h=80&b=2".to_owned());
        assert_eq!(rows[0].larger(), Some(Larger::Address("https://x/thumbnail?a=1&w=480&h=300&b=2".to_owned())));
    }

    #[test]
    fn a_download_takes_what_is_not_saved_and_not_refused() {
        let (mut rows, _) = list(&format!("{A} {B}"));
        looked(&mut rows, 1, Err(PanoError::new(ErrKind::NoImage, "gone")), |_| String::new(), false);
        assert_eq!(rows.iter().map(Entry::wanted).collect::<Vec<_>>(), vec![true, false]);

        let outcomes = vec![Outcome { input: A.to_owned(), pano_id: Some(A.to_owned()), result: Ok(saved()) }];
        let new = news(&rows, &[0, 1], &outcomes);
        assert_eq!(new.len(), 1);
        for (id, o) in new {
            assert_eq!(finished(&mut rows, id, o), Some(PathBuf::from("a.jpg")));
        }
        assert!(!rows[0].wanted());
        assert_eq!(rows[0].date.as_deref(), Some("2019-04-06"));
        assert!(news(&rows, &[0, 1], &outcomes).is_empty(), "what the row already says is not news");
    }
}
