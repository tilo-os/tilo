/// The Appearance page at night, with the pictures the image ships as the session serves them:
/// the wallpaper picker's grid of wide cards, laid out in the page in the dark theme.
scenario "the wallpaper picker at night" {
    stage(
        device.wallpaper,
        device.Wallpaper(
            picture: "",
            shipped: "alps",
            catalogue: [
                device.ShippedWallpaper(
                    id: "alps",
                    title: "View in an easterly direction towards the Western Alps at the location of Grenoble",
                    author: "Dktue",
                    license: "CC0-1.0",
                    license_url: "https://creativecommons.org/publicdomain/zero/1.0/",
                    tone: "mid",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "cloud-sea",
                    title: "Aiguille Rousse in sea of clouds, 2018",
                    author: "DimiTalen",
                    license: "CC0-1.0",
                    license_url: "https://creativecommons.org/publicdomain/zero/1.0/",
                    tone: "light",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "dunes",
                    title: "Utah Dunes Landscape - West Desert District",
                    author: "Bob Wick, Bureau of Land Management Utah",
                    license: "public-domain",
                    license_url: "https://commons.wikimedia.org/wiki/Template:PD-USGov-BLM",
                    tone: "light",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "frost-tree",
                    title: "Baum in Kärnten 037",
                    author: "zause01",
                    license: "public-domain",
                    license_url: "https://commons.wikimedia.org/wiki/Template:PD-self",
                    tone: "light",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "rainier",
                    title: "Rainier20200906",
                    author: "Caleb Riston",
                    license: "CC0-1.0",
                    license_url: "https://creativecommons.org/publicdomain/zero/1.0/",
                    tone: "mid",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "moonlit-fjord",
                    title: "Waxing half moon over Brofjorden 1",
                    author: "W.carter",
                    license: "CC0-1.0",
                    license_url: "https://creativecommons.org/publicdomain/zero/1.0/",
                    tone: "dark",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "earthset",
                    title: "The Edge of Two Worlds (art002e009285)",
                    author: "NASA",
                    license: "public-domain",
                    license_url: "https://commons.wikimedia.org/wiki/Template:PD-USGov-NASA",
                    tone: "dark",
                    thumbnail: "",
                ),
                device.ShippedWallpaper(
                    id: "andromeda",
                    title: "Andromeda Galaxy 2025",
                    author: "Brody Wesner",
                    license: "CC0-1.0",
                    license_url: "https://creativecommons.org/publicdomain/zero/1.0/",
                    tone: "dark",
                    thumbnail: "",
                ),
            ],
        ),
    )
    let a = settings.appearance
    settings.set_mode(a, "dark")
    let s = root Settings
    s.pane = "appearance"
}
