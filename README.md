# VNC MCP Server


A small Rust MCP server that connects to one configured VNC/RFB server over `stdio`. It provides screen capture and mouse and keyboard input tools to an MCP client. It opens its own VNC connection; it does not control an already-open `vncviewer` window.


## Build


Requires Rust 1.85 or newer.


```sh
cargo build --release
```


## Configure


Set these environment variables on the MCP server process:


| Variable | Default | Description |
| --- | --- | --- |
| `VNC_HOST` | `127.0.0.1` | VNC server hostname or IP address |
| `VNC_PORT` | `5900` | RFB TCP port |
| `VNC_TIMEOUT` | `8` | Socket timeout in seconds |
| `VNC_PASSWORD` | unset | Password for RFB `VNC Authentication`, when required |


For a local server, for example:


```sh
export VNC_HOST=127.0.0.1
export VNC_PORT=5900
export VNC_PASSWORD='your-vnc-password'
./target/release/vnc-mcp-server
```


In your MCP client, configure the command as the absolute path to `target/release/vnc-mcp-server`, and pass the connection settings in that process's environment. Keep the password in the client's local secret or environment configuration; do not commit it to this repository.


## Tools

- `vnc_connect` and `vnc_disconnect`
- `vnc_status`
- `vnc_screenshot` (fresh frame by default; third-size image first, with half-size and original variants available)
- `vnc_click`, `vnc_move_mouse`, and `vnc_scroll` (mouse-wheel scrolling with 1–20 steps)
- `vnc_type_text` and `vnc_press_key` (supports key chords such as `Ctrl+Alt+Delete`)

Screenshots are returned as standard MCP `image/png` blocks. Image-capable clients can display them directly without an external Base64 decoder. A fresh screenshot caches one frame and returns its third-size variant; request `variant: "half"` for the same frame if details are unclear, and `variant: "original"` only if the half-size image is still unclear. Set `refresh: true` when requesting a new frame with a specified variant. Each captured frame has a monotonically increasing `frame_id`.


The server supports RFB security types `None` and `VNC Authentication`, plus the `Raw` framebuffer encoding and `DesktopSize` pseudo-encoding. When the server offers both authentication modes, a configured `VNC_PASSWORD` makes the server choose password authentication.


## Security


Classic RFB `VNC Authentication` uses DES and only the first eight password bytes. It authenticates the connection but does not encrypt screen or input traffic. Use a trusted network or an SSH tunnel, and do not expose the VNC port directly to the internet. See [RFC 6143](https://www.rfc-editor.org/rfc/rfc6143.html).


## License


MIT. See [LICENSE](LICENSE).



## Codex skills

Reusable Windows desktop skills are documented in [skills/README.md](skills/README.md): screen unlock, Windows time zones, desktop icons, and the English keyboard layout.

## Screenshot variants

`vnc_screenshot` captures a fresh frame and caches its original pixels. It returns the third-size image by default; PNG variants are encoded only when requested. If details are unclear, request `{"variant":"half"}` from that cached frame; request `{"variant":"original"}` only if half size is still unclear. A request with a `variant` reuses the cached frame unless `{"refresh":true}` is set.

Each response includes a standard MCP `image` block (`mimeType: image/png`, with image bytes in Base64) and metadata containing a monotonically increasing `frame_id`. MCP clients that support image blocks can display the image directly without an external Python conversion. Incomplete RFB framebuffer updates are retried; the server does not return a frame that could contain pixels left over from an older image.
