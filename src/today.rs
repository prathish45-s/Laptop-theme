use super::*;
use std::{fs, path::PathBuf};
use windows::Data::Json::{JsonArray, JsonObject, JsonValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: i32,
    pub day: i32,
}
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
impl Date {
    pub fn now() -> Self {
        let t = unsafe { GetLocalTime() };
        Self {
            year: t.wYear as _,
            month: t.wMonth as _,
            day: t.wDay as _,
        }
    }
    pub fn stamp(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    fn count(self) -> i32 {
        let y = self.year;
        match self.month {
            2 if y % 400 == 0 || (y % 4 == 0 && y % 100 != 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }
    fn shift(self, n: i32) -> Self {
        let months = (self.year * 12 + self.month - 1 + n).clamp(12, 119999);
        let mut d = Self {
            year: months / 12,
            month: months % 12 + 1,
            ..self
        };
        d.day = d.day.min(d.count());
        d
    }
    fn start(self) -> i32 {
        let y = self.year - i32::from(self.month < 3);
        (y + y / 4 - y / 100
            + y / 400
            + [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][self.month as usize - 1]
            + 1)
            % 7
    }
    pub fn weekday(self) -> usize {
        ((self.start() + self.day - 1) % 7) as _
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.split('-');
        let d = Self {
            year: it.next()?.parse().ok()?,
            month: it.next()?.parse().ok()?,
            day: it.next()?.parse().ok()?,
        };
        ((1..=9999).contains(&d.year)
            && (1..=12).contains(&d.month)
            && (1..=d.count()).contains(&d.day)
            && it.next().is_none())
        .then_some(d)
    }
}

#[derive(Clone)]
pub struct Event {
    pub date: Date,
    pub time: String,
    pub title: String,
}
impl Event {
    pub fn from_text(date: Date, value: &str) -> Option<Self> {
        let s = value.trim();
        let (time, title) = match s.split_once(' ') {
            Some((t, name)) if t.contains(':') => {
                let (h, m) = t.split_once(':')?;
                if h.len() > 2 || m.len() != 2 {
                    return None;
                }
                let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
                if h > 23 || m > 59 {
                    return None;
                }
                (format!("{h:02}:{m:02}"), name.trim())
            }
            _ => (String::new(), s),
        };
        if title.is_empty() {
            return None;
        }
        Some(Self {
            date,
            time,
            title: title.to_string(),
        })
    }
    pub fn label(&self) -> String {
        format!("{} {}", self.time, self.title).trim().into()
    }
}

pub enum Action {
    Add(Date),
    Edit(usize),
    Delete(usize),
    Stay,
    Close,
}
pub struct Today {
    pub today: Date,
    selected: Date,
    pub events: Vec<Event>,
    page: usize,
    path: PathBuf,
}
const PAGE: usize = 4;
const WIDTH: f32 = 356.;
impl Today {
    pub fn load(path: PathBuf) -> Result<Self> {
        let mut events = vec![];
        let date = Date::now();
        match fs::read_to_string(&path) {
            Ok(s) => {
                let array = JsonArray::Parse(&HSTRING::from(s))?;
                for i in 0..array.Size()? {
                    let obj = array.GetObjectAt(i)?;
                    let date = Date::parse(
                        &obj.GetNamedString(&HSTRING::from("date"))?
                            .to_string_lossy(),
                    )
                    .ok_or_else(|| Error::new(E_INVALIDARG, "Invalid calendar date"))?;
                    events.push(Event {
                        date,
                        title: obj
                            .GetNamedString(&HSTRING::from("title"))?
                            .to_string_lossy(),
                        time: obj
                            .GetNamedStringOrDefault(&HSTRING::from("time"), &HSTRING::new())?
                            .to_string_lossy(),
                    });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::new(E_FAIL, e.to_string())),
        }
        events.sort_by_key(|a| (a.date, a.time.clone()));
        Ok(Self {
            today: date,
            selected: date,
            events,
            page: 0,
            path,
        })
    }
    pub fn write(&mut self, idx: Option<usize>, item: Option<Event>) -> Result<()> {
        let mut entries = self.events.clone();
        if let Some(i) = idx {
            entries.remove(i);
        }
        entries.extend(item);
        entries.sort_by_key(|a| (a.date, a.time.clone()));
        let data = JsonArray::new()?;
        for e in &entries {
            let obj = JsonObject::new()?;
            for (k, v) in [
                ("title", e.title.clone()),
                ("date", e.date.stamp()),
                ("time", e.time.clone()),
            ] {
                obj.SetNamedValue(
                    &HSTRING::from(k),
                    &JsonValue::CreateStringValue(&HSTRING::from(v))?,
                )?;
            }
            data.Append(&obj.cast::<windows::Data::Json::IJsonValue>()?)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, data.Stringify()?.to_string_lossy())
            .and_then(|_| fs::rename(&tmp, &self.path))
            .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        self.events = entries;
        self.page = self.page.min(self.count().saturating_sub(1) / PAGE);
        Ok(())
    }
    pub fn midnight(&mut self, day: Date) {
        if self.today == self.selected {
            self.selected = day;
            self.page = 0;
        }
        self.today = day;
    }
    fn rows(&self) -> impl Iterator<Item = (usize, &Event)> {
        self.events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.date == self.selected)
    }
    fn count(&self) -> usize {
        self.rows().count()
    }
    pub fn click(&mut self, x: f32, y: f32) -> Action {
        if y < 46. {
            if x > WIDTH - 48. {
                return Action::Close;
            }
            self.selected = if x < 46. {
                self.selected.shift(-1)
            } else if x >= WIDTH - 88. {
                self.selected.shift(1)
            } else {
                self.today
            };
            self.page = 0;
        } else if (70. ..262.).contains(&y) && x >= 17. && x < 339. {
            let index = ((y - 70.) / 32.) as i32 * 7 + ((x - 17.) / 46.) as i32;
            let day = index + 1 - self.selected.start();
            if (1..=self.selected.count()).contains(&day) {
                self.selected.day = day;
                self.page = 0;
            }
        } else if (262. ..304.).contains(&y) && x > 244. {
            return Action::Add(self.selected);
        } else if (304. ..432.).contains(&y) {
            let n = self.page * PAGE + ((y - 304.) / 32.) as usize;
            if let Some((i, _)) = self.rows().nth(n) {
                return if x > 312. {
                    Action::Delete(i)
                } else {
                    Action::Edit(i)
                };
            }
        } else if y >= 432. {
            if x < 68. {
                self.page = self.page.saturating_sub(1);
            }
            if x > WIDTH - 68. && (self.page + 1) * PAGE < self.count() {
                self.page += 1;
            }
        }
        Action::Stay
    }
    pub fn draw(&self, g: &Graphics, x: f32, top: f32, a: f32) {
        let d = self.selected;
        let r = |x0: f32, y: f32, w: f32, h: f32| rect(x + x0, top + y, w, h);
        let label = |s: &str, x: f32, y: f32, w: f32, h: f32, opacity: f32| {
            g.text(s, r(x, y, w, h), a * opacity, true, false)
        };
        label("‹", 8., 6., 40., 40., 1.);
        label(
            &format!("{}  {}", MONTHS[d.month as usize - 1], d.year),
            52.,
            6.,
            188.,
            40.,
            1.,
        );
        label("›", 268., 6., 40., 40., 1.);
        label("×", 310., 6., 38., 40., 1.);
        for (i, day) in DAYS.iter().enumerate() {
            label(day, 17. + 46. * i as f32, 44., 46., 26., 0.68);
        }
        for n in 1..=d.count() {
            let index = d.start() + n - 1;
            let (x, y) = (
                17. + 46. * (index % 7) as f32,
                70. + 32. * (index / 7) as f32,
            );
            let date = Date { day: n, ..d };
            if n == d.day {
                g.selection(r(x + 7., y, 32., 30.), a * 0.88);
            } else if date == self.today {
                g.pill(r(x + 7., y, 32., 30.), 15., a * 0.8);
            }
            label(&n.to_string(), x, y, 46., 28., 1.);
            if self.events.iter().any(|e| e.date == date) {
                g.selection(r(x + 21., y + 26., 4., 4.), a);
            }
        }
        g.text(
            &format!(
                "{}  ·  {} {}",
                DAYS[d.weekday()],
                d.day,
                MONTHS[d.month as usize - 1]
            ),
            r(20., 262., 212., 40.),
            a,
            false,
            false,
        );
        g.selection(r(244., 266., 96., 32.), a * 0.88);
        label("+  Event", 244., 266., 96., 32., 1.);
        if self.count() == 0 {
            label("No events scheduled", 12., 320., 332., 70., 0.62);
        }
        for (row, (_, e)) in self.rows().skip(self.page * PAGE).take(PAGE).enumerate() {
            let y = 304. + 32. * row as f32;
            g.text(
                if e.time.is_empty() {
                    "All day"
                } else {
                    &e.time
                },
                r(20., y, 58., 30.),
                a * 0.7,
                false,
                false,
            );
            g.text(&e.title, r(86., y, 221., 30.), a, false, false);
            label("×", 310., y, 32., 30., 1.);
        }
        if self.count() > PAGE {
            label("‹", 10., 432., 56., 30., 1.);
            label(
                &format!("{} / {}", self.page + 1, self.count().div_ceil(PAGE)),
                75.,
                432.,
                206.,
                30.,
                0.8,
            );
            label("›", 290., 432., 56., 30., 1.);
        } else {
            label(
                "Click the month to return to today",
                0.,
                432.,
                WIDTH,
                30.,
                0.62,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_event_round_trip() {
        let p =
            std::env::temp_dir().join(format!("Frostbar-test-{}-events.json", std::process::id()));
        let mut c = Today::load(p.clone()).unwrap();
        let day = c.today;
        c.write(None, Event::from_text(day, "14:05 Call \"Jo\" ☀"))
            .unwrap();
        let mut c = Today::load(p.clone()).unwrap();
        assert_eq!(c.events[0].label(), "14:05 Call \"Jo\" ☀");
        c.write(Some(0), Event::from_text(day, "New title"))
            .unwrap();
        assert_eq!(Today::load(p.clone()).unwrap().events[0].title, "New title");
        c.write(Some(0), None).unwrap();
        assert!(Today::load(p.clone()).unwrap().events.is_empty());
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn leap_days_and_year_boundaries() {
        let day = Date::parse("2024-02-29").unwrap();
        assert_eq!(day.weekday(), 4);
        assert!(Date::parse("2100-02-29").is_none());
        assert_eq!(
            Date::parse("2025-01-10").unwrap().shift(-1).stamp(),
            "2024-12-10"
        );
        assert!(Event::from_text(day, "25:14 bad").is_none());
    }
}
