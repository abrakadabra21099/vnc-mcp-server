use std::env;
use std::io::{self, BufRead, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use base64::Engine;
use des::Des;
use des::cipher::{Block, BlockCipherEncrypt, KeyInit};
use serde_json::{Value, json};

const MAX_PIXELS: usize = 24_000_000;
const MAX_TEXT_CHARS: usize = 4_000;
const MAX_REASON_BYTES: usize = 4_096;
const MAX_NAME_BYTES: usize = 1_048_576;
const MAX_CLIPBOARD_BYTES: usize = 1_048_576;
const MAX_FRAME_CAPTURE_ATTEMPTS: usize = 3;
const MAX_SCROLL_STEPS: i64 = 20;

type AppResult<T> = Result<T, String>;

struct VncClient {
    host: String,
    port: u16,
    password: String,
    timeout: Duration,
    stream: Option<TcpStream>,
    width: u16,
    height: u16,
    framebuffer: Vec<u8>,
    frame_id: u64,
    screenshot_variants: Option<ScreenshotVariants>,
}

#[derive(Clone, Copy)]
enum ScreenshotVariant {
    Third,
    Half,
    Original,
}

impl ScreenshotVariant {
    fn parse(args: &Value) -> AppResult<Self> {
        match args.get("variant") {
            None => Ok(Self::Third),
            Some(Value::String(value)) if value == "third" => Ok(Self::Third),
            Some(Value::String(value)) if value == "half" => Ok(Self::Half),
            Some(Value::String(value)) if value == "original" => Ok(Self::Original),
            Some(Value::String(_)) => {
                Err("variant must be 'third', 'half', or 'original'".to_owned())
            }
            Some(_) => Err("variant must be a string".to_owned()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Third => "third",
            Self::Half => "half",
            Self::Original => "original",
        }
    }
}

struct ScreenshotImage {
    width: u16,
    height: u16,
    png: Vec<u8>,
}

struct ScreenshotVariants {
    frame_id: u64,
    original: Option<ScreenshotImage>,
    half: Option<ScreenshotImage>,
    third: Option<ScreenshotImage>,
}

impl ScreenshotVariants {
    fn get(&self, variant: ScreenshotVariant) -> Option<&ScreenshotImage> {
        match variant {
            ScreenshotVariant::Third => self.third.as_ref(),
            ScreenshotVariant::Half => self.half.as_ref(),
            ScreenshotVariant::Original => self.original.as_ref(),
        }
    }

    fn set(&mut self, variant: ScreenshotVariant, image: ScreenshotImage) {
        match variant {
            ScreenshotVariant::Third => self.third = Some(image),
            ScreenshotVariant::Half => self.half = Some(image),
            ScreenshotVariant::Original => self.original = Some(image),
        }
    }
}

struct FrameCoverage {
    width: usize,
    height: usize,
    words_per_row: usize,
    bits: Vec<u64>,
}

impl FrameCoverage {
    fn new(width: u16, height: u16) -> AppResult<Self> {
        let width = width as usize;
        let height = height as usize;
        let words_per_row = width.div_ceil(u64::BITS as usize);
        let word_count = words_per_row
            .checked_mul(height)
            .ok_or_else(|| "frame coverage size overflow".to_owned())?;
        Ok(Self {
            width,
            height,
            words_per_row,
            bits: vec![0; word_count],
        })
    }

    fn mark_rect(&mut self, x: usize, y: usize, width: usize, height: usize) {
        if width == 0 || height == 0 {
            return;
        }
        let end_x = x + width;
        for row in y..y + height {
            let row_offset = row * self.words_per_row;
            let first_word = x / u64::BITS as usize;
            let last_word = (end_x - 1) / u64::BITS as usize;
            for word_index in first_word..=last_word {
                let word_start = word_index * u64::BITS as usize;
                let start_bit = x.saturating_sub(word_start);
                let end_bit = (end_x - word_start).min(u64::BITS as usize);
                let mask = low_bits_mask(end_bit) & !low_bits_mask(start_bit);
                self.bits[row_offset + word_index] |= mask;
            }
        }
    }

    fn is_complete(&self) -> bool {
        for row in 0..self.height {
            let row_offset = row * self.words_per_row;
            for word_index in 0..self.words_per_row {
                let covered_pixels =
                    (self.width - word_index * u64::BITS as usize).min(u64::BITS as usize);
                if self.bits[row_offset + word_index] != low_bits_mask(covered_pixels) {
                    return false;
                }
            }
        }
        true
    }
}

fn low_bits_mask(bit_count: usize) -> u64 {
    match bit_count {
        0 => 0,
        n if n >= u64::BITS as usize => u64::MAX,
        n => (1_u64 << n) - 1,
    }
}

fn append_pointer_event(events: &mut Vec<u8>, x: u16, y: u16, buttons: u8) {
    events.extend_from_slice(&[5, buttons]);
    events.extend_from_slice(&x.to_be_bytes());
    events.extend_from_slice(&y.to_be_bytes());
}

fn append_key_event(events: &mut Vec<u8>, keysym: u32, down: bool) {
    events.extend_from_slice(&[4, u8::from(down), 0, 0]);
    events.extend_from_slice(&keysym.to_be_bytes());
}

impl VncClient {
    fn from_env() -> AppResult<Self> {
        let host = env::var("VNC_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
        let port = env::var("VNC_PORT")
            .unwrap_or_else(|_| "5900".to_owned())
            .parse::<u16>()
            .map_err(|_| "VNC_PORT must be an integer between 1 and 65535".to_owned())?;
        if port == 0 {
            return Err("VNC_PORT must be between 1 and 65535".to_owned());
        }
        let timeout_secs = env::var("VNC_TIMEOUT")
            .unwrap_or_else(|_| "8".to_owned())
            .parse::<u64>()
            .map_err(|_| "VNC_TIMEOUT must be a positive number of seconds".to_owned())?;
        if timeout_secs == 0 {
            return Err("VNC_TIMEOUT must be a positive number of seconds".to_owned());
        }
        Ok(Self {
            host,
            port,
            password: env::var("VNC_PASSWORD").unwrap_or_default(),
            timeout: Duration::from_secs(timeout_secs),
            stream: None,
            width: 0,
            height: 0,
            framebuffer: Vec::new(),
            frame_id: 0,
            screenshot_variants: None,
        })
    }

    fn connected(&self) -> bool {
        self.stream.is_some()
    }

    fn status(&self) -> Value {
        json!({
            "connected": self.connected(),
            "host": self.host,
            "port": self.port,
            "width": self.width,
            "height": self.height,
        })
    }

    fn connect(&mut self) -> AppResult<Value> {
        if self.connected() {
            return Ok(self.status());
        }
        let socket_address = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| format!("Cannot resolve VNC host: {e}"))?
            .next()
            .ok_or_else(|| "VNC host resolved to no addresses".to_owned())?;
        let stream = TcpStream::connect_timeout(&socket_address, self.timeout)
            .map_err(|e| format!("Cannot connect to VNC server: {e}"))?;
        stream.set_nodelay(true).map_err(io_error)?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(io_error)?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(io_error)?;
        self.stream = Some(stream);

        let handshake = (|| -> AppResult<()> {
            let banner = self.read_exact(12)?;
            if &banner[..4] != b"RFB " || banner[11] != b'\n' {
                return Err(format!("Invalid RFB protocol banner: {banner:?}"));
            }
            let major = parse_decimal(&banner[4..7])?;
            let minor = parse_decimal(&banner[8..11])?;
            let version = if (major, minor) >= (3, 8) {
                8
            } else if (major, minor) >= (3, 7) {
                7
            } else {
                3
            };
            let client_banner = if version == 8 {
                b"RFB 003.008\n".to_vec()
            } else if version == 7 {
                b"RFB 003.007\n".to_vec()
            } else {
                b"RFB 003.003\n".to_vec()
            };
            self.write_all(&client_banner)?;

            let security_type = if version == 3 {
                let selected = read_u32(self)?;
                if selected == 0 {
                    return Err(self.read_reason("VNC server rejected connection")?);
                }
                if selected != 1 && selected != 2 {
                    return Err(format!("Unsupported VNC security type {selected}"));
                }
                selected as u8
            } else {
                let count = self.read_exact(1)?[0] as usize;
                if count == 0 {
                    return Err(self.read_reason("VNC server offered no security type")?);
                }
                let offered = self.read_exact(count)?;
                let selected = if !self.password.is_empty() && offered.contains(&2) {
                    2
                } else if offered.contains(&1) {
                    1
                } else if offered.contains(&2) {
                    return Err("VNC server requires a password; set VNC_PASSWORD".to_owned());
                } else {
                    return Err(format!("Unsupported VNC security types: {offered:?}"));
                };
                self.write_all(&[selected])?;
                selected
            };

            if security_type == 2 {
                if self.password.is_empty() {
                    return Err("VNC server requires a password; set VNC_PASSWORD".to_owned());
                }
                let challenge = self.read_exact(16)?;
                self.write_all(&vnc_auth_response(&challenge, &self.password)?)?;
            }

            if version >= 7 || security_type != 1 {
                let result = read_u32(self)?;
                if result != 0 {
                    let message = if version == 8 {
                        self.read_reason("VNC authentication failed")?
                    } else {
                        "VNC authentication failed".to_owned()
                    };
                    return Err(message);
                }
            }

            self.write_all(&[1])?; // ClientInit: share the existing desktop.
            let server_init = self.read_exact(24)?;
            self.width = u16::from_be_bytes([server_init[0], server_init[1]]);
            self.height = u16::from_be_bytes([server_init[2], server_init[3]]);
            self.check_dimensions(self.width, self.height)?;
            self.screenshot_variants = None;
            let name_len = u32::from_be_bytes(server_init[20..24].try_into().unwrap()) as usize;
            if name_len > MAX_NAME_BYTES {
                return Err("VNC desktop name is too large".to_owned());
            }
            self.read_exact(name_len)?;
            self.framebuffer = vec![0; self.width as usize * self.height as usize * 3];

            // 32-bit little-endian true color, RGB shifts 16/8/0.
            let pixel_format = [32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0];
            let mut set_pixel_format = vec![0, 0, 0, 0];
            set_pixel_format.extend_from_slice(&pixel_format);
            self.write_all(&set_pixel_format)?;
            let mut encodings = vec![2, 0, 0, 2];
            encodings.extend_from_slice(&0_i32.to_be_bytes());
            encodings.extend_from_slice(&(-223_i32).to_be_bytes()); // DesktopSize pseudo-encoding.
            self.write_all(&encodings)?;
            Ok(())
        })();

        if let Err(error) = handshake {
            self.disconnect();
            return Err(error);
        }
        Ok(self.status())
    }

    fn disconnect(&mut self) -> Value {
        self.stream = None;
        self.width = 0;
        self.height = 0;
        self.framebuffer.clear();
        self.screenshot_variants = None;
        json!({ "connected": false })
    }

    fn screenshot(&mut self, variant: ScreenshotVariant, refresh: bool) -> AppResult<(u64, bool)> {
        let captured_new_frame = refresh || self.screenshot_variants.is_none();
        if captured_new_frame {
            self.capture_screenshot()?;
            self.frame_id = self.frame_id.wrapping_add(1);
            self.screenshot_variants = Some(ScreenshotVariants {
                frame_id: self.frame_id,
                original: None,
                half: None,
                third: None,
            });
        }

        let image_is_cached = self
            .screenshot_variants
            .as_ref()
            .expect("screenshot variants are initialized")
            .get(variant)
            .is_some();
        if !image_is_cached {
            let width = self.width;
            let height = self.height;
            let image = match variant {
                ScreenshotVariant::Original => ScreenshotImage {
                    width,
                    height,
                    png: encode_png(width, height, &self.framebuffer)?,
                },
                ScreenshotVariant::Half | ScreenshotVariant::Third => {
                    let factor = match variant {
                        ScreenshotVariant::Half => 2,
                        ScreenshotVariant::Third => 3,
                        ScreenshotVariant::Original => unreachable!(),
                    };
                    let (scaled_width, scaled_height, scaled_rgb) =
                        downsample_rgb(width, height, &self.framebuffer, factor)?;
                    ScreenshotImage {
                        width: scaled_width,
                        height: scaled_height,
                        png: encode_png(scaled_width, scaled_height, &scaled_rgb)?,
                    }
                }
            };
            self.screenshot_variants
                .as_mut()
                .expect("screenshot variants are initialized")
                .set(variant, image);
        }

        let frame_id = self
            .screenshot_variants
            .as_ref()
            .expect("screenshot variants are initialized")
            .frame_id;
        Ok((frame_id, captured_new_frame))
    }

    fn screenshot_image(&self, variant: ScreenshotVariant) -> &ScreenshotImage {
        self.screenshot_variants
            .as_ref()
            .and_then(|variants| variants.get(variant))
            .expect("requested screenshot variant is initialized")
    }

    fn capture_screenshot(&mut self) -> AppResult<()> {
        if !self.connected() {
            self.connect()?;
        }
        self.screenshot_variants = None;
        for attempt in 0..MAX_FRAME_CAPTURE_ATTEMPTS {
            // Return the buffer only after this request covers every pixel.
            let mut coverage = FrameCoverage::new(self.width, self.height)?;
            let mut request = vec![3, 0]; // Non-incremental framebuffer update.
            request.extend_from_slice(&0_u16.to_be_bytes());
            request.extend_from_slice(&0_u16.to_be_bytes());
            request.extend_from_slice(&self.width.to_be_bytes());
            request.extend_from_slice(&self.height.to_be_bytes());
            self.write_all(&request)?;

            loop {
                let message_type = self.read_exact(1)?[0];
                match message_type {
                    0 => {
                        self.read_exact(1)?; // padding
                        let rect_count = read_u16(self)?;
                        for _ in 0..rect_count {
                            let header = self.read_exact(12)?;
                            let x = u16::from_be_bytes([header[0], header[1]]) as usize;
                            let y = u16::from_be_bytes([header[2], header[3]]) as usize;
                            let width = u16::from_be_bytes([header[4], header[5]]) as usize;
                            let height = u16::from_be_bytes([header[6], header[7]]) as usize;
                            let encoding = i32::from_be_bytes(header[8..12].try_into().unwrap());
                            if encoding == -223 {
                                self.check_dimensions(width as u16, height as u16)?;
                                self.width = width as u16;
                                self.height = height as u16;
                                self.framebuffer = vec![0; width * height * 3];
                                coverage = FrameCoverage::new(self.width, self.height)?;
                                continue;
                            }
                            if encoding != 0 {
                                return Err(format!(
                                    "VNC encoding {encoding} is unsupported; Raw is supported"
                                ));
                            }
                            if x + width > self.width as usize
                                || y + height > self.height as usize
                                || width.saturating_mul(height) > MAX_PIXELS
                            {
                                return Err(
                                    "VNC server sent an invalid framebuffer rectangle".to_owned()
                                );
                            }
                            let pixel_count = width
                                .checked_mul(height)
                                .ok_or_else(|| "VNC rectangle size overflow".to_owned())?;
                            let pixels = self.read_exact(pixel_count * 4)?;
                            for row in 0..height {
                                let src = row * width * 4;
                                let dst = ((y + row) * self.width as usize + x) * 3;
                                for col in 0..width {
                                    let source = src + col * 4;
                                    let target = dst + col * 3;
                                    self.framebuffer[target] = pixels[source + 2];
                                    self.framebuffer[target + 1] = pixels[source + 1];
                                    self.framebuffer[target + 2] = pixels[source];
                                }
                            }
                            coverage.mark_rect(x, y, width, height);
                        }

                        if coverage.is_complete() {
                            return Ok(());
                        }
                        if attempt + 1 == MAX_FRAME_CAPTURE_ATTEMPTS {
                            return Err(format!(
                                "VNC server returned an incomplete framebuffer after {MAX_FRAME_CAPTURE_ATTEMPTS} full-frame requests"
                            ));
                        }
                        break;
                    }
                    2 => {} // Bell
                    3 => {
                        self.read_exact(3)?;
                        let size = read_u32(self)? as usize;
                        if size > MAX_CLIPBOARD_BYTES {
                            return Err("VNC clipboard message is too large".to_owned());
                        }
                        self.read_exact(size)?;
                    }
                    other => return Err(format!("Unsupported VNC server message type {other}")),
                }
            }
        }

        unreachable!("frame capture loop always returns or reports failure")
    }

    fn click(&mut self, x: i64, y: i64, button: u8) -> AppResult<Value> {
        if !(1..=3).contains(&button) {
            return Err("button must be 1 (left), 2 (middle), or 3 (right)".to_owned());
        }
        let (x, y) = self.coordinates(x, y)?;
        let mask = 1 << (button - 1);
        self.screenshot_variants = None;
        let mut events = Vec::with_capacity(12);
        append_pointer_event(&mut events, x, y, mask);
        append_pointer_event(&mut events, x, y, 0);
        self.write_all(&events)?;
        Ok(json!({ "ok": true, "x": x, "y": y, "button": button }))
    }

    fn move_mouse(&mut self, x: i64, y: i64) -> AppResult<Value> {
        let (x, y) = self.coordinates(x, y)?;
        self.screenshot_variants = None;
        let mut event = Vec::with_capacity(6);
        append_pointer_event(&mut event, x, y, 0);
        self.write_all(&event)?;
        Ok(json!({ "ok": true, "x": x, "y": y }))
    }

    fn scroll(&mut self, x: i64, y: i64, direction: &str, steps: i64) -> AppResult<Value> {
        if !(1..=MAX_SCROLL_STEPS).contains(&steps) {
            return Err(format!("steps must be between 1 and {MAX_SCROLL_STEPS}"));
        }
        let button_mask = match direction {
            "up" => 1 << 3,
            "down" => 1 << 4,
            _ => return Err("direction must be 'up' or 'down'".to_owned()),
        };
        let (x, y) = self.coordinates(x, y)?;
        self.screenshot_variants = None;
        for _ in 0..steps {
            // RFB maps wheel-up/down to pointer buttons 4 and 5.
            let mut event = Vec::with_capacity(6);
            append_pointer_event(&mut event, x, y, button_mask);
            self.write_all(&event)?;
            std::thread::sleep(Duration::from_millis(30));
            event.clear();
            append_pointer_event(&mut event, x, y, 0);
            self.write_all(&event)?;
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(json!({
            "ok": true,
            "x": x,
            "y": y,
            "direction": direction,
            "steps": steps,
        }))
    }

    fn coordinates(&mut self, x: i64, y: i64) -> AppResult<(u16, u16)> {
        if !self.connected() {
            self.connect()?;
        }
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return Err(format!(
                "Coordinates must be within 0..{}, 0..{}",
                self.width - 1,
                self.height - 1
            ));
        }
        Ok((x as u16, y as u16))
    }

    fn type_text(&mut self, text: &str) -> AppResult<Value> {
        let character_count = text.chars().count();
        if character_count > MAX_TEXT_CHARS {
            return Err(format!("Text exceeds {MAX_TEXT_CHARS} characters"));
        }
        if !self.connected() {
            self.connect()?;
        }
        self.screenshot_variants = None;
        let mut events = Vec::with_capacity(character_count * 16);
        for character in text.chars() {
            let codepoint = character as u32;
            let keysym = if codepoint <= 0xff {
                codepoint
            } else {
                0x0100_0000 | codepoint
            };
            append_key_event(&mut events, keysym, true);
            append_key_event(&mut events, keysym, false);
        }
        self.write_all(&events)?;
        Ok(json!({ "ok": true, "characters": character_count }))
    }

    fn press_key(&mut self, name: &str) -> AppResult<Value> {
        let parts = name.split('+').collect::<Vec<_>>();
        if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
            return Err("Key name cannot contain an empty part".to_owned());
        }
        let keysyms = parts
            .iter()
            .map(|part| key_to_keysym(part))
            .collect::<AppResult<Vec<_>>>()?;
        if !self.connected() {
            self.connect()?;
        }
        self.screenshot_variants = None;
        let mut events = Vec::with_capacity(keysyms.len() * 16);
        for keysym in &keysyms[..keysyms.len() - 1] {
            append_key_event(&mut events, *keysym, true);
        }
        let key = *keysyms.last().unwrap();
        append_key_event(&mut events, key, true);
        append_key_event(&mut events, key, false);
        for keysym in keysyms[..keysyms.len() - 1].iter().rev() {
            append_key_event(&mut events, *keysym, false);
        }
        self.write_all(&events)?;
        Ok(json!({ "ok": true, "key": name }))
    }

    fn check_dimensions(&self, width: u16, height: u16) -> AppResult<()> {
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| "Framebuffer size overflow".to_owned())?;
        if width == 0 || height == 0 || pixels > MAX_PIXELS {
            return Err(format!("Unsupported framebuffer size {width}x{height}"));
        }
        Ok(())
    }

    fn read_exact(&mut self, size: usize) -> AppResult<Vec<u8>> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| "Not connected to a VNC server".to_owned())?;
        let mut bytes = vec![0; size];
        stream
            .read_exact(&mut bytes)
            .map_err(|e| format!("Reading from VNC server failed: {e}"))?;
        Ok(bytes)
    }

    fn write_all(&mut self, bytes: &[u8]) -> AppResult<()> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| "Not connected to a VNC server".to_owned())?;
        stream
            .write_all(bytes)
            .map_err(|e| format!("Writing to VNC server failed: {e}"))
    }

    fn read_reason(&mut self, fallback: &str) -> AppResult<String> {
        let length = read_u32(self)? as usize;
        if length > MAX_REASON_BYTES {
            return Err(format!("{fallback}: server reason is too long"));
        }
        let reason = String::from_utf8_lossy(&self.read_exact(length)?).into_owned();
        Ok(if reason.is_empty() {
            fallback.to_owned()
        } else {
            reason
        })
    }
}

fn io_error(error: io::Error) -> String {
    error.to_string()
}

fn parse_decimal(bytes: &[u8]) -> AppResult<u16> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid RFB protocol version".to_owned())?;
    text.parse()
        .map_err(|_| "Invalid RFB protocol version".to_owned())
}

fn read_u16(client: &mut VncClient) -> AppResult<u16> {
    let bytes = client.read_exact(2)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32(client: &mut VncClient) -> AppResult<u32> {
    let bytes = client.read_exact(4)?;
    Ok(u32::from_be_bytes(bytes.try_into().unwrap()))
}

fn vnc_auth_response(challenge: &[u8], password: &str) -> AppResult<[u8; 16]> {
    if challenge.len() != 16 {
        return Err("VNC authentication challenge must be 16 bytes".to_owned());
    }
    let mut key = [0_u8; 8];
    for (out, byte) in key.iter_mut().zip(password.as_bytes().iter().take(8)) {
        *out = byte.reverse_bits();
    }
    let cipher = Des::new_from_slice(&key).map_err(|e| format!("Cannot initialize DES: {e}"))?;
    let mut response = [0_u8; 16];
    for (index, block) in challenge.chunks_exact(8).enumerate() {
        let mut encrypted = Block::<Des>::default();
        encrypted.copy_from_slice(block);
        cipher.encrypt_block(&mut encrypted);
        response[index * 8..index * 8 + 8].copy_from_slice(&encrypted);
    }
    Ok(response)
}

fn encode_png(width: u16, height: u16, rgb: &[u8]) -> AppResult<Vec<u8>> {
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header error: {e}"))?;
        writer
            .write_image_data(rgb)
            .map_err(|e| format!("PNG encoding error: {e}"))?;
    }
    Ok(output)
}

fn downsample_rgb(
    width: u16,
    height: u16,
    rgb: &[u8],
    factor: usize,
) -> AppResult<(u16, u16, Vec<u8>)> {
    if factor < 2 {
        return Err("downsample factor must be at least 2".to_owned());
    }
    let source_width = width as usize;
    let source_height = height as usize;
    if source_width == 0 || source_height == 0 {
        return Err("cannot downsample an empty framebuffer".to_owned());
    }
    let expected_len = source_width
        .checked_mul(source_height)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or_else(|| "framebuffer size overflow while downsampling".to_owned())?;
    if rgb.len() != expected_len {
        return Err("framebuffer size does not match its dimensions".to_owned());
    }

    let target_width = (source_width / factor).max(1);
    let target_height = (source_height / factor).max(1);
    let output_len = target_width
        .checked_mul(target_height)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or_else(|| "downsampled framebuffer size overflow".to_owned())?;
    let mut output = vec![0; output_len];

    for target_y in 0..target_height {
        let source_y_start = target_y * source_height / target_height;
        let source_y_end = ((target_y + 1) * source_height / target_height).max(source_y_start + 1);
        for target_x in 0..target_width {
            let source_x_start = target_x * source_width / target_width;
            let source_x_end =
                ((target_x + 1) * source_width / target_width).max(source_x_start + 1);
            let sample_count =
                ((source_x_end - source_x_start) * (source_y_end - source_y_start)) as u32;
            let mut channel_sums = [0_u32; 3];

            for source_y in source_y_start..source_y_end {
                for source_x in source_x_start..source_x_end {
                    let source_offset = (source_y * source_width + source_x) * 3;
                    for (channel, sum) in channel_sums.iter_mut().enumerate() {
                        *sum += rgb[source_offset + channel] as u32;
                    }
                }
            }

            let target_offset = (target_y * target_width + target_x) * 3;
            for (channel, sum) in channel_sums.iter().enumerate() {
                output[target_offset + channel] = ((sum + sample_count / 2) / sample_count) as u8;
            }
        }
    }

    Ok((target_width as u16, target_height as u16, output))
}

fn key_to_keysym(name: &str) -> AppResult<u32> {
    let value = match name {
        "BackSpace" => 0xff08,
        "Tab" => 0xff09,
        "Return" | "Enter" => 0xff0d,
        "Escape" | "Esc" => 0xff1b,
        "Home" => 0xff50,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "PageUp" => 0xff55,
        "PageDown" => 0xff56,
        "End" => 0xff57,
        "Insert" => 0xff63,
        "Delete" => 0xffff,
        "Shift" => 0xffe1,
        "Control" | "Ctrl" => 0xffe3,
        "Alt" => 0xffe9,
        "Meta" => 0xffe7,
        "Super" => 0xffeb,
        "Space" => 0x20,
        "F1" => 0xffbe,
        "F2" => 0xffbf,
        "F3" => 0xffc0,
        "F4" => 0xffc1,
        "F5" => 0xffc2,
        "F6" => 0xffc3,
        "F7" => 0xffc4,
        "F8" => 0xffc5,
        "F9" => 0xffc6,
        "F10" => 0xffc7,
        "F11" => 0xffc8,
        "F12" => 0xffc9,
        _ => {
            let mut characters = name.chars();
            if let (Some(character), None) = (characters.next(), characters.next()) {
                character as u32
            } else {
                return Err(format!("Unsupported key name {name:?}"));
            }
        }
    };
    Ok(value)
}

fn tool_definitions() -> Value {
    json!([
        {"name":"vnc_connect","description":"Connect to the configured VNC server and return screen dimensions.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"vnc_status","description":"Show VNC connection state and screen dimensions.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"vnc_screenshot","description":"Capture a fresh VNC frame and cache its original, half-size, and third-size variants. PNG variants are encoded lazily when requested. Without arguments, return only the third-size image first. If details are unclear, request variant='half'; request variant='original' only if the half-size image is still unclear. A variant request returns the cached image from the same frame; set refresh=true to capture a new frame. Metadata includes a monotonically increasing frame_id.","inputSchema":{"type":"object","properties":{"variant":{"type":"string","enum":["third","half","original"],"description":"Return the third-size, half-size, or original image from the last captured frame. Defaults to third when omitted."},"refresh":{"type":"boolean","description":"Capture a new frame instead of returning a cached variant. Defaults to true when variant is omitted and false when a variant is specified."}},"additionalProperties":false}},
        {"name":"vnc_click","description":"Click at pixel coordinates. Button 1=left, 2=middle, 3=right.","inputSchema":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"},"button":{"type":"integer","default":1}},"required":["x","y"],"additionalProperties":false}},
        {"name":"vnc_move_mouse","description":"Move the pointer to pixel coordinates without clicking.","inputSchema":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"}},"required":["x","y"],"additionalProperties":false}},
        {"name":"vnc_scroll","description":"Scroll the VNC view at pixel coordinates using the mouse wheel. Use direction 'up' or 'down'; steps defaults to 1 and is limited to 20.","inputSchema":{"type":"object","properties":{"x":{"type":"integer"},"y":{"type":"integer"},"direction":{"type":"string","enum":["up","down"]},"steps":{"type":"integer","default":1}},"required":["x","y","direction"],"additionalProperties":false}},
        {"name":"vnc_type_text","description":"Type text into the currently focused VNC window.","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}},
        {"name":"vnc_press_key","description":"Press a key or chord such as Enter, F1, or Ctrl+Alt+Delete.","inputSchema":{"type":"object","properties":{"key":{"type":"string"}},"required":["key"],"additionalProperties":false}},
        {"name":"vnc_disconnect","description":"Disconnect from the configured VNC server.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}
    ])
}

fn call_tool(client: &mut VncClient, name: &str, args: &Value) -> AppResult<Vec<Value>> {
    match name {
        "vnc_connect" => Ok(vec![text_content(client.connect()?)?]),
        "vnc_status" => Ok(vec![text_content(client.status())?]),
        "vnc_disconnect" => Ok(vec![text_content(client.disconnect())?]),
        "vnc_screenshot" => {
            let variant = ScreenshotVariant::parse(args)?;
            let refresh = optional_bool(args, "refresh")?.unwrap_or(args.get("variant").is_none());
            let (frame_id, captured_new_frame) = client.screenshot(variant, refresh)?;
            let image = client.screenshot_image(variant);
            Ok(vec![
                text_content(json!({
                    "variant": variant.name(),
                    "width": image.width,
                    "height": image.height,
                    "frame_id": frame_id,
                    "captured_new_frame": captured_new_frame,
                }))?,
                json!({"type":"image","data":base64::engine::general_purpose::STANDARD.encode(&image.png),"mimeType":"image/png"}),
            ])
        }
        "vnc_click" => {
            let x = required_i64(args, "x")?;
            let y = required_i64(args, "y")?;
            let button = optional_i64(args, "button").unwrap_or(1);
            let button =
                u8::try_from(button).map_err(|_| "button must be 1, 2, or 3".to_owned())?;
            Ok(vec![text_content(client.click(x, y, button)?)?])
        }
        "vnc_move_mouse" => {
            let x = required_i64(args, "x")?;
            let y = required_i64(args, "y")?;
            Ok(vec![text_content(client.move_mouse(x, y)?)?])
        }
        "vnc_scroll" => {
            let x = required_i64(args, "x")?;
            let y = required_i64(args, "y")?;
            let direction = args
                .get("direction")
                .and_then(Value::as_str)
                .ok_or_else(|| "direction must be a string".to_owned())?;
            let steps = match args.get("steps") {
                None => 1,
                Some(value) => value
                    .as_i64()
                    .ok_or_else(|| "steps must be an integer".to_owned())?,
            };
            Ok(vec![text_content(client.scroll(x, y, direction, steps)?)?])
        }
        "vnc_type_text" => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "text must be a string".to_owned())?;
            Ok(vec![text_content(client.type_text(text)?)?])
        }
        "vnc_press_key" => {
            let key = args
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| "key must be a string".to_owned())?;
            Ok(vec![text_content(client.press_key(key)?)?])
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

fn text_content(value: Value) -> AppResult<Value> {
    let text =
        serde_json::to_string(&value).map_err(|e| format!("JSON serialization failed: {e}"))?;
    Ok(json!({ "type": "text", "text": text }))
}

fn required_i64(args: &Value, name: &str) -> AppResult<i64> {
    args.get(name)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{name} must be an integer"))
}

fn optional_i64(args: &Value, name: &str) -> Option<i64> {
    args.get(name).and_then(Value::as_i64)
}

fn optional_bool(args: &Value, name: &str) -> AppResult<Option<bool>> {
    match args.get(name) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{name} must be a boolean")),
    }
}

fn handle_request(client: &mut VncClient, request: &Value) -> Option<Value> {
    let method = request.get("method")?.as_str()?;
    let id = request.get("id");
    if method.starts_with("notifications/") || method == "$/cancelRequest" {
        return None;
    }
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let result: AppResult<Value> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2024-11-05")),
            "capabilities": {"tools":{"listChanged":false}},
            "serverInfo":{"name":"vnc-mcp-server","version":"0.2.0"}
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params.get("arguments").unwrap_or(&Value::Null);
            call_tool(client, name, args)
                .map(|content| json!({"content":content,"isError":false}))
                .or_else(|error| {
                    Ok(json!({"content":[{"type":"text","text":error}],"isError":true}))
                })
        }
        other => Err(format!("Method not found: {other}")),
    };

    let Some(id) = id else { return None };
    Some(match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(error) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":error}}),
    })
}

fn run() -> AppResult<()> {
    let mut client = VncClient::from_env()?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(io_error)?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => handle_request(&mut client, &request),
            Err(error) => Some(json!({
                "jsonrpc":"2.0","id":Value::Null,
                "error":{"code":-32700,"message":format!("Parse error: {error}")}
            })),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response).map_err(|e| e.to_string())?;
            output.write_all(b"\n").map_err(io_error)?;
            output.flush().map_err(io_error)?;
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("vnc-mcp-server: {error}");
        std::process::exit(1);
    }
}
