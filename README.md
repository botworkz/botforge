# botforge

Build, boot and test VM images on one machine.

- **[`botforge/`](./botforge)**: the CLI, and the container image that has QEMU and all else it needs.
- **[`botforge-plugin-host/`](./botforge-plugin-host)** and **[`botforge-plugins/`](./botforge-plugins)**: how it loads
  plugins, and those that come with it: `docker`, `github` and `pigz`.
- **[`botforge-contract/`](./botforge-contract)**: a library, not a program, that the API, the job program and the
  client of a builder share. The builder runs `botforge build` and `botforge test` as jobs in a Kubernetes cluster;
  [CONTRACT.md](./botforge-contract/CONTRACT.md) says how.
- **[`botforge-job/`](./botforge-job)**: the job program, which runs botforge in a job's pod. It and the library are of no
  use by themselves yet: the API that starts the jobs isn't here so far.
- **[`botspawn/`](./botspawn)**: starts botforge's container in the current repository.

botforge, its plugins and botspawn were in [botworkz/tools](https://github.com/botworkz/tools) up to v0.7.16.

## botspawn

`botspawn` is to botforge what bazelisk is to bazel: `.botforgeversion` in a repository pins the version, and
`botspawn ARGS...` fetches that one and runs `botforge ARGS...` with it. Nothing but docker has to be installed.

The file has the image, such as `ghcr.io/botworkz/botforge/botforge:0.8.1`, and `botspawn` finds it from anywhere in a
repository with a `botforge.yaml`. The container runs as the user who calls it, has the repository at the same path as
outside, and `/dev/kvm`. It gets `SHASSET_CACHE` and the `AWS_` credentials from the environment, and is removed when it
ends. `botspawn -v ARGS...` shows the pull.

It is for Linux on x86_64, and its user has to be allowed to use docker and `/dev/kvm`. To install the newest release's
into `~/.local/bin`, which is also put into the shell's `PATH`:

```
curl -fsSL https://raw.githubusercontent.com/botworkz/botforge/main/botspawn/install.sh | bash
```

`BOTSPAWN_VERSION=X.Y.Z` in front of `bash` takes that release. Those up to 0.8.1 have no `botspawn`.

## Releases

`VERSION` says what the next release is. When a value without a suffix lands on `main`, CI publishes the image
`ghcr.io/botworkz/botforge/botforge`, with the plugins in it, and a GitHub Release with the `botforge` and
`botspawn` binaries. Versions start at 0.8.0 here, above all that `tools` released.
