// Populated map with saved places and a selected place.
scenario "a map with saved places" {
    invoke(
        take_in(
            atlas,
            [
                Place(
                    name: "Rijksmuseum",
                    key: "osm:rijks",
                    category: .museum,
                    address: "Museumstraat 1, 1071 XX Amsterdam",
                    latitude: 52.36,
                    longitude: 4.8852,
                    phone: "+31 20 674 7000",
                    website: "https://www.rijksmuseum.nl",
                    kept: true,
                    found: true,
                    collection: "Favorites",
                ),
                Place(
                    name: "Vondelpark",
                    key: "osm:vondelpark",
                    category: .park,
                    address: "Vondelpark, 1071 AA Amsterdam",
                    latitude: 52.3579,
                    longitude: 4.8686,
                    kept: true,
                    found: true,
                    collection: "Favorites",
                ),
                Place(
                    name: "Bocca Coffee",
                    key: "osm:bocca",
                    category: .cafe,
                    address: "Kerkstraat 96, 1017 GP Amsterdam",
                    latitude: 52.3642,
                    longitude: 4.8878,
                    kept: false,
                    found: true,
                ),
            ],
        ),
    )
    invoke(open_place(atlas, "osm:rijks"))
}
