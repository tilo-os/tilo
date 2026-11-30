scenario "playing" {
    stage(
        device.lock_screen,
        staged_lock(
            staged_status(),
            .some(
                device.Media(
                    title: "Clair de lune",
                    subtitle: "Claude Debussy",
                    playing: true,
                    can_toggle: true,
                    can_previous: true,
                    can_next: true,
                    position: 42,
                    length: 180,
                    artwork: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAACXUlEQVR42uXQZ1ITABRF4bcw69hGxbGNDWnSpEmv0puEGnqAFCAJpBFSCOkJECCgYxs3dH1Zx/1xFvAduZG9xs3MFW6lr3A7lcedZB53k5e4l7jE/fgFHsQu8DB6jkfa4+McnkRyeHp0hqLwGZ6FT/E8dIoXwRO8DJzg1WEWr7U3/izeHmTwzpfBe28aH7RiTwol7hRKXUmU7SdRvp9AxV4Clc44qhxxVDtiqLHHULsbRd1OFPXbx2jQGm0RNFkjaLZE0GI+QqvWthVG+2YYHRshdJlC6DYF0bMeRO9aAH2rAfSvHGJAG1z2Y2jJj+HFA4waDzBm9GF8wYeJeS8m57yY0oQZb5j1QJjx0zM6gBk/M+2GMONnDTqAGT9ncEGY8QtTOoAZb/y2D2HGL07qAGb80sQehBm/XBjAjF8dd0KY8WtjOoAZvz7qgDDjTSM6gBm/MWKHMOO3hnUAM948tAthxlsGdQAz3jqwA2HG2woDmPE7/TqAGb/7dRvCjLf36QBmvKPXBmHGOwsDmPF7PVYIM97VrQOY8e4uC4QZ7+nUAcx4b6cZwoz3degAZry/fQvCjD9s0wHM+EDbJoQZH2zVAcz4UMsGhBl/1KwDmPGRLyYIM/64MIAZH21ahzDjY406gBmfaNABzPhk/RqEGZ8qDGDGp+tWIcz4zGcdwIzP1q5AmPGnNTqAGX9WswxhxueqdQAz/rxqCcKMv6jUAcz4/KdFCDP+qjCAGX9dYYQw47+X6wBm/I+yBQgz/mepDmDG/yqdhzDjf5foAGb8n49zEGb832IdwIz/p/0HJoOra3R30IQAAAAASUVORK5CYII=",
                ),
            ),
            .none,
            false,
            [],
            false,
        ),
    )
}
