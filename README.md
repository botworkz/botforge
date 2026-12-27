# botforge

Build, boot and test VM images on one machine.

- **[`botforge/`](./botforge)**: the CLI, and the container image that has QEMU and all else it needs.
- **[`botforge-plugin-host/`](./botforge-plugin-host)** and **[`botforge-plugins/`](./botforge-plugins)**: how it loads
  plugins, and those that come with it: `docker`, `github` and `pigz`.
- **[`botspawn/`](./botspawn)**: starts botforge's container in the current repository.

All of it was in [botworkz/tools](https://github.com/botworkz/tools) up to v0.7.16. Until the first release from here,
that is where the published image is.

## Releases

`VERSION` says what the next release is. When a value without a suffix lands on `main`, CI publishes the image
`ghcr.io/botworkz/botforge/botforge`, with the plugins in it, and a GitHub Release with the `botforge` binary. Versions
start at 0.8.0 here, above all that `tools` released.
