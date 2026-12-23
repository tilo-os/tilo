//! Weather's window over its places: the commands its bar offers once, and what a reading's
//! temperature and moment say.

use tilolang_runtime::{Actor, InvokeOutcome, UiNode, Value};

use crate::fixtures::{Replica, WEATHER, Workspace};

const APP: &str = "so.tilo.weather";

/// Ada's replica on one device, with a place she follows: what a person shares, so the window
/// has a place to show and its bar offers what stands on that place.
fn week() -> Replica {
    let (ada, _) = Replica::on_device("ada", "ada-1", Workspace::new(), &[WEATHER]);
    // The window reads the person's units from Settings, which this host publishes as a session
    // does: the section's defaults, so the view runs rather than waiting on a reading.
    for meta in tilolang_tilo::platform::named_platform_packages(WEATHER.0).unwrap() {
        ada.host.runtime().load_foreign(meta).unwrap();
    }
    let locale = tilolang_runtime::ResourceRef::parse_id(
        tilolang_tilo::platform::SETTINGS_LOCALE,
        "so.tilo.settings.sections#Locale",
    )
    .unwrap();
    ada.host
        .runtime()
        .set_reading(&locale, tilolang_tilo::platform::SETTINGS_LOCALE_DEFAULTS)
        .unwrap();
    // Opening the app on this device makes the roots it keeps of its own, as a window does.
    let root = ada.host.root_of(APP).unwrap();
    ada.host
        .root_resource(
            APP,
            &crate::fixtures::type_id(&ada.host.package(APP).unwrap().meta, "Readings"),
        )
        .unwrap();
    call(
        &ada,
        "save_place",
        vec![
            Value::resource(&root),
            Value::text("Amsterdam"),
            Value::Float(52.374),
            Value::Float(4.8897),
        ],
    );
    ada.commit();
    ada
}

/// The answer of the app's action `action`, run as this replica's person.
fn call(ada: &Replica, action: &str, args: Vec<Value>) -> Value {
    let meta = &ada.host.package(APP).unwrap().meta;
    let id = crate::fixtures::action_id(meta, action);
    match ada
        .host
        .runtime()
        .invoke_action(
            &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            (id.as_str(), args),
        )
        .expect("the action runs")
    {
        InvokeOutcome::Done(value) => value,
        other => panic!("{action}: {other:?}"),
    }
}

/// The window's `actions` part: what its bar offers.
fn actions(view: &tilolang_runtime::ViewInstance) -> UiNode {
    view.tree()
        .of_kind("part")
        .into_iter()
        .find(|part| part.props.get("name") == Some(&Value::text("actions")))
        .cloned()
        .unwrap_or_else(|| panic!("the window's actions: {:#?}", view.tree()))
}

fn label(node: &UiNode) -> Option<String> {
    match node.props.get("label") {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

tilo_test_env::scenario! {
    fn weathers_window_offers_each_command_once;

    phase each_place_command_stands_in_the_bar_once;
    // The bar keeps the app's controls once each: one way to add a place, one to read its
    // forecast again, one to keep it first, one to move it to the top, and one to take it away.
    // A declared action the view never placed stands behind the bar's own "…", never a second
    // control of the row.
    {
        let ada = week();
        let mut view = ada.view(APP);
        view.poll_patches().unwrap();
        let part = actions(&view);
        let shown: Vec<String> = part
            .of_kind("ui.Button")
            .into_iter()
            // A declared action the view never placed stands behind the bar's own "…".
            .filter(|button| button.props.get("in_menu") != Some(&Value::Bool(true)))
            .chain(part.of_kind("ui.MenuItem"))
            .filter_map(label)
            .collect();
        for once in ["Add place", "Refresh", "Show first", "Move to top", "Delete place"] {
            assert_eq!(
                shown.iter().filter(|word| *word == once).count(),
                1,
                "\"{once}\" stands in the bar once: {shown:?}"
            );
        }
        for gone in ["Save a place", "Remove place"] {
            assert!(
                !shown.iter().any(|word| word == gone),
                "\"{gone}\" is not a second control of the row: {shown:?}"
            );
        }
    }

}

#[cfg(test)]
mod ported {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::common::*;
    use serde_json::{Value as Json, json};
    use tilolang_runtime::run::WebRequest;
    use tilolang_runtime::web::{WebReply, WebTransport};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value, ViewInstance};

    const SOURCE: &str = include_str!("../../../../apps/tl/weather/app.tl");

    /// A forecast body for the day the window shows, with `hours` hourly points, the current
    /// reading at hour `current`, and `temperature` degrees now.
    fn forecast_body(hours: usize, current: usize, temperature: f64) -> String {
        let times: Vec<String> = (0..hours)
            .map(|h| format!("2026-11-24T{h:02}:00"))
            .collect();
        let temps: Vec<f64> = (0..hours)
            .map(|h| f64::from(u32::try_from(h).unwrap_or(0)) + 2.0)
            .collect();
        json!({
            "current": {
                "time": format!("2026-11-24T{current:02}:00"),
                "temperature_2m": temperature,
                "apparent_temperature": 18.0,
                "relative_humidity_2m": 58.0,
                "precipitation": 2.4,
                "weather_code": 3,
                "wind_speed_10m": 12.0,
                "wind_direction_10m": 210.0,
                "pressure_msl": 1012.0,
                "is_day": 1
            },
            "hourly": {
                "time": times,
                "temperature_2m": temps,
                "precipitation_probability": vec![Some(10.0); hours],
                "weather_code": vec![61; hours],
                "is_day": vec![1; hours]
            },
            "daily": {
                "time": ["2026-11-24", "2026-11-25"],
                "weather_code": [3, 61],
                "temperature_2m_max": [24.0, 19.0],
                "temperature_2m_min": [13.0, 11.0],
                "precipitation_probability_max": [40.0, null],
                "sunrise": ["2026-11-24T05:01", "2026-11-25T05:02"],
                "sunset": ["2026-11-24T21:34", "2026-11-25T21:33"],
                "wind_speed_10m_max": [20.0, 30.0],
                "uv_index_max": [5.0, null]
            }
        })
        .to_string()
    }

    /// The days of one forecast: what names each, and the weekday each falls on.
    fn days_body(dates: &[&str]) -> String {
        let count = dates.len();
        json!({
            "current": {
                "time": "2026-06-30T02:00",
                "temperature_2m": 21.4,
                "apparent_temperature": 20.1,
                "relative_humidity_2m": 58.0,
                "precipitation": 0.0,
                "weather_code": 3,
                "wind_speed_10m": 12.0,
                "wind_direction_10m": 210.0,
                "pressure_msl": 1012.0,
                "is_day": 1
            },
            "hourly": {
                "time": ["2026-06-30T02:00"],
                "temperature_2m": [21.4],
                "precipitation_probability": [10.0],
                "weather_code": [3],
                "is_day": [1]
            },
            "daily": {
                "time": dates,
                "weather_code": vec![3; count],
                "temperature_2m_max": vec![24.0; count],
                "temperature_2m_min": vec![13.0; count],
                "precipitation_probability_max": vec![40.0; count],
                "sunrise": vec!["2026-06-30T05:01"; count],
                "sunset": vec!["2026-06-30T21:34"; count],
                "wind_speed_10m_max": vec![20.0; count],
                "uv_index_max": vec![5.0; count]
            }
        })
        .to_string()
    }

    /// An air-quality reading whose ozone the service omitted.
    const AIR: &str = r#"{"current":{
        "time":"2026-06-30T02:00",
        "european_aqi":32.0,
        "us_aqi":41.0,
        "pm2_5":8.4,
        "pm10":14.2,
        "nitrogen_dioxide":18.0,
        "ozone":null
    }}"#;

    /// What the place search answers for Amsterdam: two of that name, one matched by another
    /// name, a repeat and a place that merely contains it.
    const GEOCODE: &str = r#"{"results":[
        {"name":"Amsterdam","latitude":52.374,"longitude":4.8897,"country":"Netherlands","country_code":"NL","admin1":"North Holland","timezone":"Europe/Amsterdam"},
        {"name":"Amsterdam","latitude":40.5,"longitude":-80.6,"country":"United States","country_code":"US","admin1":"Ohio","timezone":"America/New_York"},
        {"name":"eMvelo","latitude":-26.5,"longitude":30.0,"country":"South Africa","country_code":"ZA","admin1":"Mpumalanga","timezone":"Africa/Johannesburg"},
        {"name":"Amsterdam","latitude":40.5,"longitude":-80.6,"country":"United States","country_code":"US","admin1":"Ohio","timezone":"America/New_York"},
        {"name":"New Amsterdam","latitude":38.1,"longitude":-85.8,"country":"United States","country_code":"US","admin1":"Indiana","timezone":"America/Kentucky/Louisville"}
    ]}"#;

    /// The device's network, as the weather services answer it: what was asked, and the answer
    /// each service gives.
    #[derive(Clone)]
    struct Services {
        asked: Rc<RefCell<Vec<WebRequest>>>,
        /// The forecast's body and status.
        forecast: Rc<RefCell<(u16, String)>>,
        /// The air quality's body, and whether it answers at all.
        air: Rc<RefCell<(u16, String)>>,
        /// The place search's body.
        geocode: Rc<RefCell<String>>,
    }

    impl Default for Services {
        fn default() -> Self {
            Self {
                asked: Rc::new(RefCell::new(Vec::new())),
                forecast: Rc::new(RefCell::new((200, forecast_body(30, 2, 20.0)))),
                air: Rc::new(RefCell::new((200, AIR.to_owned()))),
                geocode: Rc::new(RefCell::new(GEOCODE.to_owned())),
            }
        }
    }

    impl Services {
        fn urls(&self) -> Vec<String> {
            self.asked
                .borrow()
                .iter()
                .map(|request| request.url.clone())
                .collect()
        }

        fn serve_forecast(&self, status: u16, body: &str) {
            *self.forecast.borrow_mut() = (status, body.to_owned());
        }
    }

    impl WebTransport for Services {
        fn fetch(&self, request: &WebRequest) -> WebReply {
            self.asked.borrow_mut().push(request.clone());
            let (status, body) = if request.url.contains("air-quality-api") {
                self.air.borrow().clone()
            } else if request.url.contains("geocoding-api") {
                (200, self.geocode.borrow().clone())
            } else {
                self.forecast.borrow().clone()
            };
            WebReply {
                status,
                status_text: if status == 200 { "OK" } else { "Forbidden" }.to_owned(),
                headers: Vec::new(),
                body: body.into_bytes(),
            }
        }
    }

    struct Weather {
        rt: Runtime,
        app: App,
        root: ResourceRef,
        services: Services,
    }

    impl Weather {
        fn new(imperial: bool) -> Self {
            let authority = TestAuthority::new();
            let rt = Runtime::new(ResourceStore::in_memory(), authority.clone()).unwrap();
            let services = Services::default();
            rt.set_web(services.clone());
            rt.set_clock(|| "2026-11-24T09:30:00Z".to_owned());
            // Settings is the platform's own app: its region and formats are read for the units
            // every reading is drawn in.
            let settings = tilolang_tilo::platform::platform_packages()
                .expect("the platform packages read")
                .into_iter()
                .find(|package| package.app == "so.tilo.settings.sections")
                .expect("settings is a platform package");
            rt.load_foreign(settings.clone()).expect("settings loads");
            let app = App::compile(SOURCE, &[settings]);
            authority.trust(&app.load(&rt));
            let root = rt.create_root("Locations").unwrap();
            // What this device keeps of its own, as opening the app makes it.
            let readings_ty = app
                .meta()
                .types
                .iter()
                .find(|declared| declared.name == "Readings")
                .expect("the readings type")
                .id
                .clone();
            rt.create_root_at(
                &format!("devices/local/{}/root-{readings_ty}", app.meta().app),
                &readings_ty,
            )
            .expect("the device's readings");
            let locale = tilolang_runtime::ResourceRef::parse_id(
                "settings/locale",
                "so.tilo.settings.sections#Locale",
            )
            .expect("the locale's address");
            rt.set_reading(
                &locale,
                if imperial {
                    r#"{"measurement": "Imperial"}"#
                } else {
                    r#"{"measurement": "Metric"}"#
                },
            )
            .expect("the region and formats read");
            Self {
                rt,
                app,
                root,
                services,
            }
        }

        fn call(&self, action: &str, given: &[(&str, Value)]) -> InvokeOutcome {
            let id = self.app.action(action);
            let args = self.app.args(&self.rt, action, given);
            self.rt
                .invoke_action(&me(), (id.as_str(), args))
                .unwrap_or_else(|error| panic!("{action}: {error:?}"))
        }

        fn step(&self, name: &str) {
            self.call(name, &[("w", Value::resource(&self.root))]);
        }

        fn save(&self, name: &str, latitude: f64, longitude: f64) -> ResourceRef {
            returned_ref(self.call(
                "save_place",
                &[
                    ("w", Value::resource(&self.root)),
                    ("name", Value::text(name)),
                    ("latitude", Value::Float(latitude)),
                    ("longitude", Value::Float(longitude)),
                ],
            ))
        }

        /// Reads every place, as the window does once a second, until the update has read them
        /// all.
        fn refresh(&self) {
            self.step("refresh");
            for _ in 0..self.listed(&self.root, "places") {
                self.step("poll_weather");
            }
        }

        fn field(&self, at: &ResourceRef, field: &str) -> Json {
            self.rt.project(&Value::resource(at))["fields"][field].clone()
        }

        /// How many items a collection field holds, as the store projects it.
        fn listed(&self, at: &ResourceRef, field: &str) -> usize {
            let projected = self.field(at, field);
            match projected["count"].as_u64() {
                Some(count) => usize::try_from(count).expect("a count fits"),
                None => panic!("{field} is {projected}"),
            }
        }

        /// What a record field holds, as the store projects it: the nested record it names.
        fn inner(&self, at: &ResourceRef, field: &str, name: &str) -> Json {
            match self.rt.read(at, field).unwrap() {
                Value::Ref(held) => {
                    self.rt.project(&Value::resource(&held.target))["fields"][name].clone()
                }
                other => panic!("{field} is {other:?}"),
            }
        }

        /// One field of each record a collection field holds.
        fn items_of(&self, at: &ResourceRef, field: &str, name: &str) -> Vec<Json> {
            let items = match self.rt.read(at, field).unwrap() {
                Value::List(items) => items,
                other => panic!("{field} is {other:?}"),
            };
            items
                .into_iter()
                .map(|item| {
                    let Value::Ref(held) = item else {
                        panic!("an item of {field} is no record")
                    };
                    self.rt
                        .read(&held.target, name)
                        .unwrap_or_else(|error| panic!("{name} of an item of {field}: {error:?}"))
                        .project_owned()
                })
                .collect()
        }

        /// The document this device keeps its readings in: each device has one of its own.
        fn readings(&self) -> ResourceRef {
            let meta = self.app.meta();
            let ty = meta
                .types
                .iter()
                .find(|declared| declared.name == "Readings")
                .expect("the readings type")
                .id
                .clone();
            ResourceRef::root(format!("devices/local/{}/root-{ty}", meta.app), ty)
        }

        /// The reading `place` has on this device: its item in the device's readings, once it was
        /// read.
        fn here(&self, place: &ResourceRef) -> ResourceRef {
            self.finding(place).unwrap_or_else(|| {
                panic!("{} was read here, and has no reading", place.id_string())
            })
        }

        fn finding(&self, place: &ResourceRef) -> Option<ResourceRef> {
            let Value::List(items) = self
                .rt
                .read(&self.readings(), "of")
                .unwrap_or(Value::List(Vec::new()))
            else {
                panic!("the readings are a list")
            };
            items.into_iter().find_map(|item| {
                let Value::Ref(held) = item else { return None };
                let at = (*held.target).clone();
                let Ok(Value::Text(written)) = self.rt.read(&at, "place") else {
                    return None;
                };
                (written == place.id_string() || Some(&written) == place.item.as_ref())
                    .then_some(at)
            })
        }

        /// A field of `place`'s reading on this device, or what stands before it is read.
        fn reading(&self, place: &ResourceRef, field: &str) -> Json {
            match self.finding(place) {
                Some(at) => self.field(&at, field),
                None => match field {
                    "read" | "stale" | "has_air" => json!(false),
                    "trouble" => json!(""),
                    _ => Json::Null,
                },
            }
        }

        /// The window's Add place, pressed, and the field it opens.
        fn open_search(&self) -> (ViewInstance, String) {
            let mut window = self.weather_window();
            let add = of_kind(window.tree(), "ui.Button")
                .into_iter()
                .find(|button| text(button, "label") == "Add place")
                .map_or_else(
                    || panic!("no Add place in {}", dump(window.tree())),
                    |button| button.key.clone(),
                );
            window.press(&add).unwrap();
            window.poll_patches().unwrap();
            let field = of_kind(window.tree(), "ui.Autocomplete")
                .into_iter()
                .next()
                .map_or_else(
                    || panic!("no search field in {}", dump(window.tree())),
                    |field| field.key.clone(),
                );
            (window, field)
        }

        fn window(&self, view: &str, args: Vec<Value>) -> ViewInstance {
            let mut window = self
                .rt
                .open_view(&me(), &self.app.view(view), args)
                .unwrap();
            window.set_lazy_rows(false).unwrap();
            window
        }

        fn weather_window(&self) -> ViewInstance {
            self.window("weather_window", vec![Value::resource(&self.root)])
        }

        /// The place the sidebar lists under `name`.
        fn place(&self, name: &str) -> ResourceRef {
            let window = self.weather_window();
            of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .filter_map(|item| {
                    item.props.get("item").and_then(|item| match item {
                        Value::Ref(r) => Some(ResourceRef::clone(&r.target)),
                        _ => None,
                    })
                })
                .find(|place| self.field(place, "name") == json!(name))
                .unwrap_or_else(|| panic!("no place called {name} in the sidebar"))
        }
    }

    /// A value a record holds, read as JSON: what an item's own field says.
    trait Projected {
        fn project_owned(self) -> Json;
    }

    impl Projected for Value {
        fn project_owned(self) -> Json {
            match self {
                Value::Text(text) => json!(text),
                Value::Int(n) => json!(n),
                Value::Float(n) => json!(n),
                Value::Bool(flag) => json!(flag),
                Value::Opt(None) => Json::Null,
                Value::Opt(Some(held)) => held.project_owned(),
                other => panic!("{other:?} is no plain value"),
            }
        }
    }

    /// The text of a node's property, whatever option carries it.
    fn text(node: &tilolang_runtime::UiNode, name: &str) -> String {
        match node.props.get(name) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::Opt(Some(held))) => match &**held {
                Value::Text(text) => text.clone(),
                other => panic!("{name} of {} is {other:?}", node.kind),
            },
            other => panic!("{name} of {} is {other:?}", node.kind),
        }
    }

    /// Every text the tree shows, in document order.
    fn drawn(view: &ViewInstance) -> Vec<String> {
        of_kind(view.tree(), "ui.Text")
            .into_iter()
            .filter_map(|node| match node.props.get("value") {
                Some(Value::Text(text)) => Some(text.clone()),
                Some(Value::Opt(Some(held))) => match &**held {
                    Value::Text(text) => Some(text.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    tilo_test_env::scenario! {
        fn the_weather_app_reads_its_services_over_the_web_and_shows_what_they_said;

        phase a_place_is_saved_once_and_a_nearby_one_is_that_place;
        {
            let weather = Weather::new(false);
            let amsterdam = weather.save("Amsterdam", 52.374, 4.8897);
            assert_eq!(weather.field(&amsterdam, "name"), json!("Amsterdam"));
            assert_eq!(
                weather.field(&weather.root, "default")["id"],
                json!(amsterdam.id_string()),
                "a new place is the one windows show first"
            );
            // A place within a twentieth of a degree is the place already saved.
            let again = weather.save("Amsterdam CS", 52.3741, 4.8897);
            assert_eq!(again.id_string(), amsterdam.id_string());

            let berlin = weather.save("Berlin", 52.52, 13.405);
            assert_eq!(
                weather.field(&weather.root, "default")["id"],
                json!(berlin.id_string()),
                "the place saved last is the one shown first"
            );
            weather.call(
                "use_as_default",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("place", Value::resource(&amsterdam)),
                ],
            );
            weather.call(
                "move_to_top",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("place", Value::resource(&berlin)),
                ],
            );
            let window = weather.weather_window();
            let listed: Vec<String> = of_kind(window.tree(), "ui.NavItem")
                .into_iter()
                .map(|item| text(item, "label"))
                .collect();
            assert_eq!(listed, ["Berlin", "Amsterdam"], "{:?}", dump(window.tree()));

            // A place this device has not read yet still shows a leading mark of its own.
            let row = weather.window("place_row", vec![Value::resource(&amsterdam)]);
            let face = of_kind(row.tree(), "ui.ListRow")
                .into_iter()
                .next()
                .expect("the place's row");
            assert_eq!(
                text(face, "icon"),
                "map-pin",
                "a place not read yet shows where it is: {:?}",
                dump(row.tree())
            );

            weather.call(
                "remove_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("place", Value::resource(&berlin)),
                ],
            );
            assert_eq!(
                weather.field(&weather.root, "default")["id"],
                json!(amsterdam.id_string()),
                "removing another place leaves the one shown first"
            );
        }

        phase a_place_is_renamed_and_the_forecast_stays_where_it_was;
        {
            let weather = Weather::new(false);
            let place = weather.save("Amsterdam", 52.374, 4.8897);
            weather.call(
                "rename_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("place", Value::resource(&place)),
                    ("name", Value::text("  Home  ")),
                ],
            );
            assert_eq!(
                weather.field(&place, "name"),
                json!("Home"),
                "the typed name, trimmed"
            );
            assert_eq!(
                weather.field(&place, "latitude"),
                json!(52.374),
                "renaming keeps where the place is"
            );
            // The window's bar offers the rename beside its other commands.
            let mut window = weather.weather_window();
            window.poll_patches().unwrap();
            let labels: Vec<String> = of_kind(&super::actions(&window), "ui.MenuItem")
                .into_iter()
                .map(|button| text(button, "label"))
                .collect();
            assert!(
                labels.iter().any(|label| label == "Rename"),
                "the window's bar offers Rename: {labels:?}"
            );
            assert!(
                labels.iter().any(|label| label == "Move to top"),
                "the window's bar offers Move to top: {labels:?}"
            );
        }

        phase a_refresh_reads_the_forecast_and_the_air_and_the_window_draws_it_in_the_persons_units;
        {
            let weather = Weather::new(true);
            let place = weather.save("Amsterdam", 52.374, 4.8897);
            weather.step("refresh");
            assert_eq!(
                weather.reading(&place, "read"),
                json!(true),
                "the first place is read in the same call: trouble {:?} note {:?}",
                weather.reading(&place, "trouble"),
                weather.inner(&weather.readings(), "refresh", "note")
            );
            assert_eq!(
                weather.services.urls().len(),
                2,
                "one place's forecast and its air quality: {:?}",
                weather.services.urls()
            );
            assert_eq!(
                weather.inner(&weather.here(&place), "current", "temperature"),
                json!(20.0)
            );
            assert_eq!(weather.inner(&weather.here(&place), "current", "code"), json!(3));
            assert_eq!(weather.inner(&weather.here(&place), "current", "icon"), json!("cloud"));
            assert_eq!(weather.listed(&weather.here(&place), "hours"), 24, "a day of hours from now");
            assert_eq!(weather.listed(&weather.here(&place), "days"), 2);
            assert_eq!(weather.inner(&weather.here(&place), "air", "european"), json!(32.0));
            assert_eq!(weather.reading(&place, "has_air"), json!(true));
            assert_eq!(weather.reading(&place, "stale"), json!(false));
            // The window's second asks the day where the person is, for the names of its days.
            weather.step("poll_weather");
            assert_eq!(weather.field(&weather.root, "today"), json!("2026-11-24"));
            assert_eq!(
                weather.inner(&weather.readings(), "refresh", "state"),
                json!("done")
            );

            // The window draws the reading in Fahrenheit, because that is what the person chose
            // in Settings, and every hour and day with it.
            let window = weather.weather_window();
            let texts = drawn(&window);
            assert!(texts.contains(&"68°".to_owned()), "{texts:?}");
            assert!(texts.contains(&"Overcast".to_owned()), "{texts:?}");
            assert!(texts.contains(&"Tomorrow".to_owned()), "{texts:?}");
            assert!(
                texts.contains(&"UV 5".to_owned()) && texts.contains(&"Wind 12 mph".to_owned()),
                "each day says its wind and UV: {texts:?}"
            );
            assert!(texts.contains(&"Now".to_owned()), "{texts:?}");
            let mut sections: Vec<String> = of_kind(window.tree(), "ui.Section")
                .into_iter()
                .map(|section| text(section, "title"))
                .collect();
            // The week moves beside the readings in a wide window.
            sections.sort();
            assert_eq!(
                sections,
                ["Air quality", "Next 24 hours", "The week ahead"],
                "{:?}",
                dump(window.tree())
            );
            let tiles: Vec<String> = of_kind(window.tree(), "ui.StatTile")
                .into_iter()
                .map(|tile| text(tile, "label"))
                .collect();
            assert!(tiles.contains(&"Wind".to_owned()), "{tiles:?}");
            assert!(tiles.contains(&"Feels like".to_owned()), "{tiles:?}");
            assert!(tiles.contains(&"Air quality".to_owned()), "{tiles:?}");
            // A temperature glues its degree to the number, and takes no unit beside it.
            let feels = of_kind(window.tree(), "ui.StatTile")
                .into_iter()
                .find(|tile| text(tile, "label") == "Feels like")
                .expect("the feels-like tile");
            assert_eq!(text(feels, "value"), "64°", "{:?}", dump(window.tree()));
            assert!(
                !feels.props.contains_key("unit"),
                "and takes no unit beside it: {:?}",
                dump(window.tree())
            );
            // The moment a reading was fetched is a past one: the reader's clock has reached it.
            let fetched = of_kind(window.tree(), "ui.Time")
                .into_iter()
                .next()
                .expect("the reading's moment");
            assert!(
                matches!(
                    fetched.props.get("past"),
                    Some(Value::Bool(true))
                ),
                "the fetched moment reads as past: {:?}",
                dump(window.tree())
            );
        }

        phase a_forecast_reads_from_the_current_hour_with_the_days_beside_it;
        {
            let weather = Weather::new(false);
            weather
                .services
                .serve_forecast(200, &forecast_body(30, 2, 21.4));
            let place = weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            assert_eq!(weather.inner(&weather.here(&place), "current", "at"), json!("2026-11-24T02:00"));
            assert_eq!(weather.inner(&weather.here(&place), "current", "temperature"), json!(21.4));
            assert_eq!(weather.inner(&weather.here(&place), "current", "apparent"), json!(18.0));
            assert_eq!(
                weather.inner(&weather.here(&place), "current", "uv"),
                json!(5.0),
                "the current uv is today's highest"
            );
            // The hours start at the current one, and a day of them follows.
            let at: Vec<Json> = weather.items_of(&weather.here(&place), "hours", "at");
            let temperature: Vec<Json> = weather.items_of(&weather.here(&place), "hours", "temperature");
            let code: Vec<Json> = weather.items_of(&weather.here(&place), "hours", "code");
            assert_eq!(at.len(), 24, "a day of hours from now");
            assert_eq!(at[0], json!("2026-11-24T02:00"));
            assert_eq!(temperature[0], json!(4.0));
            assert_eq!(code[0], json!(61));
            let dates: Vec<Json> = weather.items_of(&weather.here(&place), "days", "date");
            let highs: Vec<Json> = weather.items_of(&weather.here(&place), "days", "high");
            let chance: Vec<Json> = weather.items_of(&weather.here(&place), "days", "chance");
            let uv: Vec<Json> = weather.items_of(&weather.here(&place), "days", "uv");
            let set: Vec<Json> = weather.items_of(&weather.here(&place), "days", "set");
            assert_eq!(dates.len(), 2);
            assert_eq!(highs, [json!(24.0), json!(19.0)]);
            assert_eq!(chance[1], json!(0.0), "a missing chance reads as none");
            assert_eq!(uv[1], json!(0.0));
            assert_eq!(set[0], json!("2026-11-24T21:34"));
            assert_eq!(
                weather.items_of(&weather.here(&place), "days", "weekday"),
                [json!(1), json!(2)],
                "2026-11-24 is a Tuesday, and the day after a Wednesday"
            );
        }

        phase a_date_names_the_weekday_it_falls_on;
        {
            let weather = Weather::new(false);
            weather.services.serve_forecast(
                200,
                &days_body(&["2026-06-29", "2028-02-29", "2026-11-28", "2026-11-29", "no date"]),
            );
            let place = weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            assert_eq!(
                weather.items_of(&weather.here(&place), "days", "weekday"),
                [
                    json!(0),
                    json!(1),
                    json!(5),
                    json!(6),
                    json!(0)
                ],
                "a Monday, a leap day, a Saturday, a Sunday, and text that is no date"
            );
        }

        phase a_body_that_is_no_forecast_says_so_rather_than_inventing_one;
        {
            let weather = Weather::new(false);
            weather.services.serve_forecast(200, r#"{"current": 3}"#);
            let place = weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            assert_eq!(weather.reading(&place, "read"), json!(false));
            assert_eq!(
                weather.reading(&place, "trouble"),
                json!("The answer wasn't a forecast")
            );
            assert_eq!(weather.listed(&weather.here(&place), "hours"), 0);
            let window = weather.weather_window();
            assert!(
                of_kind(window.tree(), "ui.Banner")
                    .iter()
                    .any(|banner| text(banner, "message") == "The answer wasn't a forecast")
            );
        }

        phase an_air_reading_keeps_what_the_service_omitted_absent;
        {
            let weather = Weather::new(false);
            let place = weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            assert_eq!(weather.inner(&weather.here(&place), "air", "european"), json!(32.0));
            assert_eq!(weather.inner(&weather.here(&place), "air", "pm2_5"), json!(8.4));
            assert_eq!(
                weather.inner(&weather.here(&place), "air", "ozone"),
                Json::Null,
                "a null pollutant stays honestly absent"
            );
            let window = weather.weather_window();
            let ozone: Vec<String> = of_kind(window.tree(), "ui.StatTile")
                .into_iter()
                .filter(|tile| text(tile, "label") == "Ozone")
                .map(|tile| text(tile, "value"))
                .collect();
            assert_eq!(ozone, ["—"]);
        }

        phase a_place_search_drops_other_names_and_repeats;
        {
            let weather = Weather::new(false);
            let (mut window, field) = weather.open_search();
            window.edit(&field, &Value::text(" amsterdam")).unwrap();
            window.poll_patches().unwrap();
            // The look waits until what is typed stops changing, and then asks once.
            weather.step("poll_weather");
            weather.step("poll_weather");
            assert_eq!(
                weather.services.urls().len(),
                1,
                "one request for the query: {:?}",
                weather.services.urls()
            );
            window.poll_patches().unwrap();
            let rows: Vec<String> = of_kind(window.tree(), "ui.Suggestion")
                .into_iter()
                .map(|row| text(row, "label"))
                .collect();
            assert_eq!(
                rows,
                [
                    "Amsterdam, North Holland, Netherlands",
                    "Amsterdam, Ohio, United States",
                    "New Amsterdam, Indiana, United States"
                ],
                "a repeat shows once, names the query matches stay, and another name goes: {}",
                dump(window.tree())
            );
        }

        phase the_addresses_ask_metric_and_carry_the_place;
        {
            let weather = Weather::new(false);
            weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            let urls = weather.services.urls();
            let forecast = &urls[0];
            assert!(forecast.contains("latitude=52.52"), "{forecast}");
            assert!(forecast.contains("longitude=13.405"), "{forecast}");
            assert!(forecast.contains("current=temperature_2m"), "{forecast}");
            assert!(forecast.contains("timezone=auto"), "{forecast}");
            assert!(forecast.contains("temperature_unit=celsius"), "{forecast}");
            assert!(forecast.contains("wind_speed_unit=kmh"), "{forecast}");
            assert!(urls[1].contains("european_aqi"), "{}", urls[1]);

            // A place name is escaped for the query string, whatever its letters.
            let (mut window, field) = weather.open_search();
            window.edit(&field, &Value::text("New York")).unwrap();
            window.poll_patches().unwrap();
            weather.step("poll_weather");
            weather.step("poll_weather");
            let asked = weather.services.urls().last().cloned().unwrap_or_default();
            assert!(asked.contains("name=New%20York"), "{asked}");
            window.edit(&field, &Value::text("München")).unwrap();
            window.poll_patches().unwrap();
            weather.step("poll_weather");
            weather.step("poll_weather");
            let asked = weather.services.urls().last().cloned().unwrap_or_default();
            assert!(asked.contains("name=M%C3%BCnchen"), "{asked}");
        }

        phase an_update_reads_a_few_places_a_second_and_can_be_stopped;
        {
            let weather = Weather::new(false);
            for (name, latitude, longitude) in [
                ("Amsterdam", 52.374, 4.8897),
                ("Berlin", 52.52, 13.405),
                ("Reykjavík", 64.1466, -21.9426),
                ("Oslo", 59.9139, 10.7522),
                ("Paris", 48.8566, 2.3522),
                ("Lisbon", 38.7223, -9.1393),
            ] {
                weather.save(name, latitude, longitude);
            }
            weather.step("refresh");
            assert_eq!(
                weather.inner(&weather.readings(), "refresh", "done"),
                json!(1),
                "the first place is read at once"
            );
            assert_eq!(
                weather.inner(&weather.readings(), "refresh", "state"),
                json!("running")
            );
            weather.step("poll_weather");
            assert_eq!(
                weather.inner(&weather.readings(), "refresh", "done"),
                json!(5),
                "four more places are read on the next second"
            );
            // Stopping leaves the place that had not been read as it was.
            weather.step("stop_refresh");
            assert_eq!(
                weather.inner(&weather.readings(), "refresh", "state"),
                json!("done")
            );
            assert_eq!(
                weather.services.urls().len(),
                10,
                "five places read, two services each, and the sixth left alone"
            );
        }

        phase a_place_that_cannot_be_read_says_why_and_keeps_what_it_had;
        {
            let weather = Weather::new(false);
            let place = weather.save("Reykjavík", 64.1466, -21.9426);
            weather.refresh();
            let first = weather.rt.read(&weather.here(&place), "current").unwrap();
            assert_eq!(weather.inner(&weather.here(&place), "current", "temperature"), json!(20.0));

            // The service refuses the next read: the place says why and keeps the reading it has.
            weather.services.serve_forecast(403, "forbidden");
            weather.refresh();
            assert_eq!(
                weather.reading(&place, "trouble"),
                json!("The weather service refused the request (HTTP 403)")
            );
            assert_eq!(weather.rt.read(&weather.here(&place), "current").unwrap(), first);
            let window = weather.weather_window();
            let banners: Vec<(String, String)> = of_kind(window.tree(), "ui.Banner")
                .into_iter()
                .map(|banner| (text(banner, "title"), text(banner, "message")))
                .collect();
            assert_eq!(
                banners,
                [
                    (
                        "Couldn't update this forecast".to_owned(),
                        "The weather service refused the request (HTTP 403)".to_owned()
                    )
                ],
                "one explanation and one retry above the saved reading"
            );
            // The forecast that stood before still stands.
            assert!(
                drawn(&window).contains(&"20°".to_owned()),
                "{:?}",
                drawn(&window)
            );
            let failed = weather.rt.read(&weather.readings(), "refresh").unwrap();
            assert_eq!(weather.rt.project(&failed)["fields"]["failed"], json!(1));
        }

        phase a_failed_place_can_be_retried_once_the_batch_finishes;
        {
            let weather = Weather::new(false);
            let first = weather.save("Berlin", 52.52, 13.405);
            weather.save("Amsterdam", 52.374, 4.8897);
            weather.services.serve_forecast(403, "forbidden");
            weather.step("refresh");
            let page = || weather.window("place_page", vec![Value::resource(&first)]);
            let running = page();
            assert_eq!(of_kind(running.tree(), "ui.ProgressBar").len(), 1);
            assert_eq!(of_kind(running.tree(), "ui.StatusLine").len(), 1);
            assert!(of_kind(running.tree(), "ui.Banner").is_empty());
            weather.step("poll_weather");
            let mut finished = page();
            let banners = of_kind(finished.tree(), "ui.Banner");
            assert_eq!(banners.len(), 1);
            assert_eq!(text(banners[0], "title"), "2 places could not be updated");
            assert!(text(banners[0], "message").contains("HTTP 403"));
            let retry = banners[0].key.clone();
            weather.services.serve_forecast(200, &forecast_body(30, 2, 20.0));
            finished.fire(&retry, "act").unwrap();
            finished.poll_patches().unwrap();
            weather.step("poll_weather");
            assert!(of_kind(page().tree(), "ui.Banner").is_empty());
            assert_eq!(weather.inner(&weather.readings(), "refresh", "failed"), json!(0));
        }

        phase a_reading_older_than_two_hours_is_marked_out_of_date;
        {
            let weather = Weather::new(false);
            let place = weather.save("Amsterdam", 52.374, 4.8897);
            weather.refresh();
            assert_eq!(weather.reading(&place, "stale"), json!(false));
            // The clock moves past the service's hour: the next poll says the reading is not
            // current.
            weather.rt.set_clock(|| "2026-11-24T12:00:00Z".to_owned());
            weather.step("poll_weather");
            assert_eq!(weather.reading(&place, "stale"), json!(true));
            let window = weather.weather_window();
            assert!(
                drawn(&window).contains(&"Out of date".to_owned()),
                "{:?}",
                drawn(&window)
            );
        }

        phase a_search_finds_places_and_a_pick_saves_one;
        {
            let weather = Weather::new(false);
            // The window's Add place opens the search, and the field is typed into as a person
            // does.
            let (mut window, field) = weather.open_search();
            window.edit(&field, &Value::text("Amsterdam")).unwrap();
            window.poll_patches().unwrap();
            // The window's polls wait until what was typed stops changing, then ask the service
            // once for it and take the rows.
            weather.step("poll_weather");
            weather.step("poll_weather");
            assert_eq!(weather.services.urls().len(), 1);
            window.poll_patches().unwrap();
            let rows: Vec<String> = of_kind(window.tree(), "ui.Suggestion")
                .into_iter()
                .map(|row| text(row, "label"))
                .collect();
            assert_eq!(
                rows,
                [
                    "Amsterdam, North Holland, Netherlands",
                    "Amsterdam, Ohio, United States",
                    "New Amsterdam, Indiana, United States"
                ],
                "{}",
                dump(window.tree())
            );

            // Taking the second row saves that Amsterdam, not the first.
            window
                .fire_with(&field, "accept", Some(&Value::text("1")))
                .unwrap();
            let place = weather.place("Amsterdam");
            assert_eq!(weather.field(&place, "region"), json!("Ohio"));
            assert_eq!(weather.field(&place, "longitude"), json!(-80.6));
        }

        phase a_place_opens_the_place_a_reference_names_not_the_one_shown_first;
        {
            let weather = Weather::new(false);
            // Two places, the second saved last, so it is the one a window shows first.
            let berlin = returned_ref(weather.call(
                "save_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("name", Value::text("Berlin")),
                    ("latitude", Value::Float(52.52)),
                    ("longitude", Value::Float(13.405)),
                    ("region", Value::text("Berlin")),
                    ("country", Value::text("Germany")),
                ],
            ));
            let amsterdam = returned_ref(weather.call(
                "save_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("name", Value::text("Amsterdam")),
                    ("latitude", Value::Float(52.374)),
                    ("longitude", Value::Float(4.8897)),
                    ("region", Value::text("North Holland")),
                    ("country", Value::text("Netherlands")),
                ],
            ));
            weather.refresh();

            // A place is a type that opens on its own: another surface asks for the place.
            let places = weather
                .app
                .meta()
                .types
                .iter()
                .find(|declared| declared.name == "Place")
                .expect("the place type")
                .id
                .clone();
            assert!(
                weather.app.meta().default_view(&places).is_some(),
                "a place has a view of its own to open in"
            );

            // Its own page draws the place it was given, not the one a window shows first.
            let page = weather.window("place_page", vec![Value::resource(&berlin)]);
            let on_the_page = drawn(&page);
            assert!(
                on_the_page.iter().any(|text| text == "Germany"),
                "the page names the place it is of: {on_the_page:?}"
            );
            assert!(
                !on_the_page.iter().any(|text| text.contains("Netherlands")),
                "and says nothing of another place: {on_the_page:?}"
            );

            // A list of results draws a place as its row: its name, its sky and its reading.
            let row = weather.window("place_row", vec![Value::resource(&berlin)]);
            let face = of_kind(row.tree(), "ui.ListRow")
                .into_iter()
                .next()
                .expect("the place's row");
            assert_eq!(text(face, "title"), "Berlin", "{:?}", dump(row.tree()));
            assert_eq!(text(face, "secondary"), "Overcast", "{:?}", dump(row.tree()));

            // The window asked for the place a reference names follows it there: Amsterdam is
            // the one it shows first, and asking for Berlin shows Berlin.
            let mut window = weather.weather_window();
            assert!(
                drawn(&window)
                    .iter()
                    .any(|text| text == "North Holland, Netherlands"),
                "the window shows the place shown first: {:?}",
                dump(window.tree())
            );
            assert!(
                window.show(&berlin).unwrap(),
                "the window answers the place it is asked to show"
            );
            window.poll_patches().unwrap();
            let after = drawn(&window);
            assert!(
                after.iter().any(|text| text == "Germany"),
                "the place asked for is the one the window draws: {after:?}"
            );
            assert!(
                !after.iter().any(|text| text.contains("Netherlands")),
                "and the place shown first is no longer drawn: {after:?}"
            );
            let list = of_kind(window.tree(), "ui.NavList")
                .into_iter()
                .next()
                .expect("the sidebar's list");
            assert_eq!(
                text(list, "selected"),
                berlin.id_string(),
                "the sidebar marks the place it draws"
            );
            assert_eq!(
                weather.field(&amsterdam, "region"),
                json!("North Holland"),
                "the place the reference did not name still stands as it was"
            );
        }

        phase a_place_is_dragged_before_another;
        {
            let weather = Weather::new(false);
            let amsterdam = weather.save("Amsterdam", 52.374, 4.8897);
            let cairo = weather.save("Cairo", 30.0444, 31.2357);
            weather.refresh();
            let mut window = weather.weather_window();
            let list = of_kind(window.tree(), "ui.NavList")
                .into_iter()
                .next()
                .expect("the sidebar's list")
                .key
                .clone();
            // The person drags Cairo onto Amsterdam: the list reports both, and the app moves
            // the place before the one it was dropped on.
            window
                .fire_with(
                    &list,
                    "reorder",
                    Some(&Value::List(vec![
                        Value::text(cairo.id_string()),
                        Value::text(amsterdam.id_string()),
                    ])),
                )
                .unwrap();
            window.poll_patches().unwrap();
            let ordered: Vec<String> = match weather.rt.read(&weather.root, "places").unwrap() {
                Value::List(items) => items
                    .into_iter()
                    .map(|item| {
                        let Value::Ref(held) = item else {
                            panic!("a place is a record")
                        };
                        match weather.rt.read(&held.target, "name").unwrap() {
                            Value::Text(name) => name,
                            other => panic!("a name is {other:?}"),
                        }
                    })
                    .collect(),
                other => panic!("places is {other:?}"),
            };
            assert_eq!(ordered, ["Cairo", "Amsterdam"], "Cairo moved before Amsterdam");
        }

        phase a_query_is_looked_up_once_it_stops_changing;
        {
            let weather = Weather::new(false);
            let (mut window, field) = weather.open_search();
            // A word typed quickly is two changes of the field and no look until it settles.
            window.edit(&field, &Value::text("A")).unwrap();
            window.poll_patches().unwrap();
            window.edit(&field, &Value::text("Am")).unwrap();
            window.poll_patches().unwrap();
            weather.step("poll_weather");
            assert!(
                weather.services.urls().is_empty(),
                "nothing is asked while the word is still being typed: {:?}",
                weather.services.urls()
            );
            weather.step("poll_weather");
            let asked = weather.services.urls();
            assert_eq!(asked.len(), 1, "one look for the settled query: {asked:?}");
            assert!(asked[0].contains("name=Am"), "{asked:?}");
        }

        phase removing_the_place_a_window_shows_moves_it_to_one_that_stands;
        {
            let weather = Weather::new(false);
            let berlin = returned_ref(weather.call(
                "save_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("name", Value::text("Berlin")),
                    ("latitude", Value::Float(52.52)),
                    ("longitude", Value::Float(13.405)),
                    ("region", Value::text("Berlin")),
                    ("country", Value::text("Germany")),
                ],
            ));
            let amsterdam = returned_ref(weather.call(
                "save_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("name", Value::text("Amsterdam")),
                    ("latitude", Value::Float(52.374)),
                    ("longitude", Value::Float(4.8897)),
                    ("region", Value::text("North Holland")),
                    ("country", Value::text("Netherlands")),
                ],
            ));
            weather.refresh();
            let mut window = weather.weather_window();
            assert!(window.show(&berlin).unwrap(), "the window shows Berlin");
            window.poll_patches().unwrap();
            assert!(
                drawn(&window).iter().any(|text| text == "Germany"),
                "Berlin is the place the window draws: {:?}",
                dump(window.tree())
            );
            // The place the window showed is removed: the window moves to the one that stands,
            // never to a reference the workspace no longer holds.
            weather.call(
                "remove_place",
                &[
                    ("w", Value::resource(&weather.root)),
                    ("place", Value::resource(&berlin)),
                ],
            );
            window.poll_patches().unwrap();
            let after = drawn(&window);
            assert!(
                after.iter().any(|text| text == "North Holland, Netherlands"),
                "the window moves to the place shown first: {after:?}"
            );
            assert!(
                !after.iter().any(|text| text.contains("Germany")),
                "the removed place is gone from the window: {after:?}"
            );
            let list = of_kind(window.tree(), "ui.NavList")
                .into_iter()
                .next()
                .expect("the sidebar's list");
            assert_eq!(
                text(list, "selected"),
                amsterdam.id_string(),
                "the sidebar marks the place the window draws"
            );
        }

        phase every_place_action_says_what_it_did;
        {
            let weather = Weather::new(false);
            let did = |name: &str| {
                weather
                    .app
                    .meta()
                    .actions
                    .iter()
                    .find(|action| action.name == name)
                    .and_then(|action| action.did.clone())
            };
            for (action, words) in [
                ("save_place", "saved a place"),
                ("use_as_default", "chose the place shown first"),
                ("move_to_top", "moved a place to the top"),
                ("move_place", "moved a place"),
                ("rename_place", "renamed a place"),
                ("remove_place", "deleted a place"),
                ("refresh", "updated the forecasts"),
                ("retry_place", "asked for a forecast again"),
            ] {
                assert_eq!(did(action).as_deref(), Some(words), "{action} in history");
            }
        }

        phase the_hours_are_drawn_as_one_trend;
        {
            let weather = Weather::new(false);
            let mut body: Json = serde_json::from_str(&forecast_body(30, 2, 20.)).unwrap();
            body["current"]["time"] = json!("2026-11-24T02:45");
            weather.services.serve_forecast(200, &body.to_string());
            weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            let berlin = weather.place("Berlin");
            let mut page = weather.window("place_page", vec![Value::resource(&berlin)]);
            assert!(drawn(&page).iter().any(|word| word == "Now"));
            assert!(drawn(&page).iter().any(|word| word == "03:00"));
            let skies: Vec<_> = of_kind(page.tree(), "ui.Icon")
                .into_iter()
                .filter_map(|icon| match icon.props.get("description")? {
                    Value::Opt(Some(value)) => value.as_text(),
                    value => value.as_text(),
                })
                .collect();
            assert!(skies.starts_with(&["Overcast", "Overcast", "Slight rain"]), "{skies:?}");
            let trend = of_kind(page.tree(), "ui.Sparkline")
                .into_iter()
                .next()
                .unwrap_or_else(|| panic!("the hours are drawn: {}", dump(page.tree())));
            let samples = match trend.props.get("samples") {
                Some(Value::List(samples)) => samples,
                other => panic!("samples are {other:?}"),
            };
            assert_eq!(samples.len(), 24, "one point an hour, as the strip shows them");
            assert!(matches!(samples.first(), Some(Value::Float(now)) if (*now - 20.).abs() < 0.01),
                "the trend starts at the live reading: {samples:?}");
            assert!(matches!(samples.get(1), Some(Value::Float(next)) if (*next - 5.).abs() < 0.01),
                "subsequent hours use the forecast");
            assert_eq!(text(trend, "unit"), "°");

            let switch = of_kind(page.tree(), "ui.Segment")
                .into_iter()
                .find(|segment| text(segment, "label") == "Precipitation")
                .unwrap()
                .key
                .clone();
            page.fire(&switch, "press").unwrap();
            page.poll_patches().unwrap();
            let chance = of_kind(page.tree(), "ui.Sparkline")[0];
            assert_eq!(text(chance, "unit"), "%");
            assert!(matches!(chance.props.get("samples"), Some(Value::List(values))
                if values.len() == 24 && matches!(values.first(), Some(Value::Float(p)) if (*p - 10.).abs() < 0.01)));
        }

        phase expired_forecasts_do_not_repeat_past_hours;
        {
            let weather = Weather::new(false);
            weather.services.serve_forecast(200, &forecast_body(2, 2, 20.));
            let berlin = weather.save("Berlin", 52.52, 13.405);
            weather.refresh();
            let page = weather.window("place_page", vec![Value::resource(&berlin)]);
            assert!(drawn(&page).iter().any(|word| word == "No hour-by-hour forecast yet."));
        }

        phase the_air_says_what_it_is_doing;
        {
            let weather = Weather::new(false);
            *weather.services.air.borrow_mut() = (500, String::new());
            let berlin = weather.save("Berlin", 52.52, 13.405);
            weather.save("Cairo", 30.0444, 31.2357);
            // The read takes the places one at a time: the first is read while the second waits.
            weather.step("refresh");
            let loading = weather.window("place_page", vec![Value::resource(&berlin)]);
            assert!(
                drawn(&loading).iter().any(|text| text == "Reading the air…"),
                "the air says it is on its way: {}",
                dump(loading.tree())
            );
            assert!(
                !of_kind(loading.tree(), "ui.Skeleton").is_empty(),
                "and draws a skeleton while it waits"
            );
            weather.step("poll_weather");
            let answered = weather.window("place_page", vec![Value::resource(&berlin)]);
            assert!(
                drawn(&answered)
                    .iter()
                    .any(|text| text == "No air-quality reading for this place."),
                "the air service refused, and the page says there is no reading: {}",
                dump(answered.tree())
            );
        }
    }
}
