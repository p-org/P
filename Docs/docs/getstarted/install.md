## Installing P 4.0

!!! info "Looking for legacy P 1.x–3.x (.NET/Java)?"
    P 4.0 (`p4-rust`) is a single native Rust binary with **zero `.NET`, Java, or Maven dependencies**.
    If you need older P 1.x instructions, see [here](../old/getstarted/install.md).

P 4.0 is **cross-platform** and runs natively on macOS, Linux, and Windows.

!!! tip "Prefer Docker? Skip installing Rust"
    If you just want to try P, or you are running in CI, you can use the
    official single-binary Docker image. It bundles only the native `p` Rust
    binary and `graphviz` (zero `.NET`, JDK, or Maven). Jump to
    [Alternative: Use the Docker image](#alternative-use-the-docker-image).

---

### :material-numeric-1-circle:{ .lg } Install Rust (1.88+)

P 4.0 is implemented in pure Rust (Edition 2024, MSRV **1.88**). Install Rust via [rustup](https://rustup.rs/):

=== "macOS / Linux"

    ```shell
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
    source "$HOME/.cargo/env"
    ```

=== "Windows"

    Download and run `rustup-init.exe` from [rustup.rs](https://rustup.rs/).

??? hint "Troubleshoot: Confirm Rust is installed"
    ```shell
    rustc --version    # must be >= 1.88.0
    cargo --version
    ```

---

### :material-numeric-2-circle:{ .lg } Build or Install the `p` CLI

Clone the repository and install the unified `p` binary from `crates/p-cli`:

```shell
git clone https://github.com/p-org/P.git
cd P
cargo install --path crates/p-cli
```

Or build a standalone release binary without installing globally:

```shell
cargo build --release -p p-cli
./target/release/p --version
```

??? hint "Troubleshoot: Confirm `p` is on your `PATH`"
    ```shell
    which p
    # ~/.cargo/bin/p
    p --version
    p --help
    ```

    If `p` is not found, ensure `$HOME/.cargo/bin` is on your `PATH`.

??? info "Optional dependencies"
    - **Graphviz (`dot`)**: Optional, for rendering state-machine / coverage graphs.
    - **Lean 4 / `PLean`**: Only required if you run deductive proofs with `p verify`. See [`p-org/PLean`](https://github.com/p-org/PLean).

---

### :material-numeric-3-circle:{ .lg } Verify Your First Project

Try compiling and model-checking a tutorial project:

```shell
p compile --pproj Tutorial/1_ClientServer/ClientServer.pproj
p check --pproj Tutorial/1_ClientServer/ClientServer.pproj -tc tcSingleClient -s 100
```

Explore all built-in subcommands with `p --help`:
`compile`, `check`, `export` (`--lean` / `--rust`), `verify`, `observe`, `fmt`, `lsp`, and `merge-scenario-coverage`.

---

### :material-numeric-4-circle:{ .lg } Recommended Editor & AI Integration (Optional)

| Purpose | Recommended Tool |
|---------|-----------------|
| Language Server (LSP 3.17) | Built-in `p lsp` (works with VS Code, Neovim, Helix, Zed, Emacs) |
| Canonical P Formatter | Built-in `p fmt` (`p fmt --check` for CI) |
| AI-assisted P development | [**PeasyAI**](peasyai.md) (Cursor / Claude Code via 20 MCP tools) |

!!! success ""
    Great :smile:! You are all set to compile, check, format, and verify your first P program :mortar_board:!

---

## Alternative: Use the Docker image

Instead of installing Rust and building locally, you can use the official
P 4.0 Docker image. It is a slim multi-stage Debian image containing **only**
the compiled native `p` Rust binary and `graphviz`.

!!! info "Prerequisite"
    You need [Docker](https://docs.docker.com/get-docker/) (or a compatible
    runtime such as Finch/Podman) installed.

### Pull or build the image

```shell
# Pull from GHCR:
docker pull ghcr.io/p-org/p:latest

# Or build locally from this repository:
docker build -t p .
```

### Compile and check a P project

Mount your P project into the container's `/workspace` directory and run `p`
commands directly:

```shell
# From the root of your P project (where the .pproj file lives)
docker run --rm -it -v "$PWD":/workspace ghcr.io/p-org/p:latest bash

# Now, inside the container:
p compile
p check -tc <testcase> -s 1000
```

You can also run one-shot commands without an interactive shell:

```shell
docker run --rm -v "$PWD":/workspace ghcr.io/p-org/p:latest p compile
docker run --rm -v "$PWD":/workspace ghcr.io/p-org/p:latest p check -tc <testcase> -s 1000
```

??? hint "Troubleshoot: verify the binary inside the image"
    ```shell
    docker run --rm ghcr.io/p-org/p:latest p --version
    ```
