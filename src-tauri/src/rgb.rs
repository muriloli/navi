//! RGB lighting through the OpenRGB SDK server (TCP 6742). OpenRGB talks to the hardware
//! (RAM over SMBus via PawnIO, keyboards over HID); this module only speaks its protocol.

use crate::ai::tools::{opt, Level, Tool};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const ADDR: &str = "127.0.0.1:6742";
const PROTOCOL: u32 = 4;

const REQUEST_CONTROLLER_COUNT: u32 = 0;
const REQUEST_CONTROLLER_DATA: u32 = 1;
const REQUEST_PROTOCOL_VERSION: u32 = 40;
const SET_CLIENT_NAME: u32 = 50;
const UPDATE_LEDS: u32 = 1050;
const UPDATE_MODE: u32 = 1101;

const HAS_SPEED: u32 = 1 << 0;
const HAS_BRIGHTNESS: u32 = 1 << 4;
const COLOR_PER_LED: u32 = 1;
const COLOR_MODE_SPECIFIC: u32 = 2;

const TYPES: &[&str] = &[
    "placa-mãe", "memória RAM", "placa de vídeo", "cooler", "fita de LED", "teclado", "mouse", "mousepad", "headset",
    "suporte de headset", "controle", "luz", "caixa de som", "virtual", "armazenamento", "gabinete", "microfone",
    "acessório", "teclado numérico",
];

struct Client {
    stream: TcpStream,
    version: u32,
}

impl Client {
    fn connect() -> Result<Self, String> {
        let stream = TcpStream::connect_timeout(&ADDR.parse().unwrap(), Duration::from_secs(2)).map_err(|_| {
            "O OpenRGB não está aberto com o servidor SDK ligado (porta 6742). Abra o OpenRGB como administrador \
             (necessário para a RAM) e inicie o servidor na aba Servidor SDK."
                .to_string()
        })?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let mut client = Client { stream, version: 0 };
        client.send(0, SET_CLIENT_NAME, b"Navi\0")?;
        client.send(0, REQUEST_PROTOCOL_VERSION, &PROTOCOL.to_le_bytes())?;
        let server = Reader::new(&client.recv(REQUEST_PROTOCOL_VERSION)?).u32()?;
        client.version = server.min(PROTOCOL);
        Ok(client)
    }

    fn send(&mut self, device: u32, id: u32, data: &[u8]) -> Result<(), String> {
        let mut packet = b"ORGB".to_vec();
        for n in [device, id, data.len() as u32] {
            packet.extend_from_slice(&n.to_le_bytes());
        }
        packet.extend_from_slice(data);
        self.stream.write_all(&packet).map_err(|e| format!("Falha ao falar com o OpenRGB: {e}"))
    }

    /// Skips unsolicited packets (e.g. device-list-updated notifications) until `id` arrives.
    fn recv(&mut self, id: u32) -> Result<Vec<u8>, String> {
        loop {
            let mut header = [0u8; 16];
            self.stream.read_exact(&mut header).map_err(|e| format!("Falha ao ler do OpenRGB: {e}"))?;
            if &header[..4] != b"ORGB" {
                return Err("Resposta inválida do OpenRGB".into());
            }
            let packet_id = u32::from_le_bytes(header[8..12].try_into().unwrap());
            let mut data = vec![0u8; u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize];
            self.stream.read_exact(&mut data).map_err(|e| format!("Falha ao ler do OpenRGB: {e}"))?;
            if packet_id == id {
                return Ok(data);
            }
        }
    }

    fn devices(&mut self) -> Result<Vec<Device>, String> {
        self.send(0, REQUEST_CONTROLLER_COUNT, &[])?;
        let count = Reader::new(&self.recv(REQUEST_CONTROLLER_COUNT)?).u32()?;
        (0..count)
            .map(|i| {
                self.send(i, REQUEST_CONTROLLER_DATA, &self.version.to_le_bytes())?;
                Device::parse(&self.recv(REQUEST_CONTROLLER_DATA)?, self.version)
            })
            .collect()
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let slice = self.data.get(self.pos..self.pos + n).ok_or("Dados truncados do OpenRGB")?;
        self.pos += n;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    fn string(&mut self) -> Result<String, String> {
        let len = self.u16()? as usize;
        Ok(String::from_utf8_lossy(self.bytes(len)?).trim_end_matches('\0').to_string())
    }

    fn colors(&mut self) -> Result<Vec<[u8; 4]>, String> {
        (0..self.u16()?).map(|_| Ok(self.bytes(4)?.try_into().unwrap())).collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Mode {
    name: String,
    value: i32,
    flags: u32,
    speed_min: u32,
    speed_max: u32,
    brightness_min: u32,
    brightness_max: u32,
    colors_min: u32,
    colors_max: u32,
    speed: u32,
    brightness: u32,
    direction: u32,
    color_mode: u32,
    colors: Vec<[u8; 4]>,
}

impl Mode {
    fn parse(r: &mut Reader, version: u32) -> Result<Self, String> {
        let name = r.string()?;
        let (value, flags, speed_min, speed_max) = (r.i32()?, r.u32()?, r.u32()?, r.u32()?);
        let (brightness_min, brightness_max) = if version >= 3 { (r.u32()?, r.u32()?) } else { (0, 0) };
        let (colors_min, colors_max, speed) = (r.u32()?, r.u32()?, r.u32()?);
        let brightness = if version >= 3 { r.u32()? } else { 0 };
        Ok(Mode {
            name,
            value,
            flags,
            speed_min,
            speed_max,
            brightness_min,
            brightness_max,
            colors_min,
            colors_max,
            speed,
            brightness,
            direction: r.u32()?,
            color_mode: r.u32()?,
            colors: r.colors()?,
        })
    }

    fn write(&self, version: u32, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.name.len() as u16 + 1).to_le_bytes());
        out.extend_from_slice(self.name.as_bytes());
        out.push(0);
        let mut put = |n: u32| out.extend_from_slice(&n.to_le_bytes());
        put(self.value as u32);
        put(self.flags);
        put(self.speed_min);
        put(self.speed_max);
        if version >= 3 {
            put(self.brightness_min);
            put(self.brightness_max);
        }
        put(self.colors_min);
        put(self.colors_max);
        put(self.speed);
        if version >= 3 {
            put(self.brightness);
        }
        put(self.direction);
        put(self.color_mode);
        out.extend_from_slice(&(self.colors.len() as u16).to_le_bytes());
        self.colors.iter().for_each(|c| out.extend_from_slice(c));
    }
}

struct Device {
    name: String,
    kind: &'static str,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: usize,
}

impl Device {
    fn parse(data: &[u8], version: u32) -> Result<Self, String> {
        let mut r = Reader::new(data);
        r.u32()?;
        let kind = TYPES.get(r.i32()? as usize).copied().unwrap_or("outro");
        let name = r.string()?;
        for _ in 0..if version >= 1 { 5 } else { 4 } {
            r.string()?;
        }
        let mode_count = r.u16()?;
        let active_mode = r.i32()?.max(0) as usize;
        let modes = (0..mode_count).map(|_| Mode::parse(&mut r, version)).collect::<Result<Vec<_>, _>>()?;
        for _ in 0..r.u16()? {
            r.string()?;
            r.bytes(16)?;
            let matrix = r.u16()? as usize;
            r.bytes(matrix)?;
            if version >= 4 {
                for _ in 0..r.u16()? {
                    r.string()?;
                    r.bytes(12)?;
                }
            }
        }
        let leds = r.u16()? as usize;
        Ok(Device { name, kind, modes, active_mode, leds })
    }

    fn matches(&self, index: usize, query: &str) -> bool {
        let q = query.to_lowercase();
        q == index.to_string() || self.name.to_lowercase().contains(&q) || self.kind.to_lowercase().contains(&q)
    }

    fn mode_index(&self, name: &str) -> Option<usize> {
        self.modes.iter().position(|m| m.name.eq_ignore_ascii_case(name))
    }
}

fn parse_color(s: &str) -> Result<[u8; 3], String> {
    let hex = s.trim().trim_start_matches('#');
    let n = (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten().ok_or(format!("Cor inválida: {s} (use #RRGGBB)"))?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn scale(percent: u8, min: u32, max: u32) -> u32 {
    (min as i64 + (max as i64 - min as i64) * percent.min(100) as i64 / 100) as u32
}

fn percent(input: &Value, key: &str) -> Option<u8> {
    input[key].as_u64().map(|n| n.min(100) as u8)
}

fn apply(client: &mut Client, index: u32, device: &Device, input: &Value) -> Result<String, String> {
    let off = opt(input, "color").is_some_and(|c| c.eq_ignore_ascii_case("off"));
    let color = opt(input, "color").filter(|_| !off).map(parse_color).transpose()?;
    let brightness = percent(input, "brightness");
    let mode_index = match opt(input, "mode") {
        Some(name) => device.mode_index(name).ok_or_else(|| {
            let names: Vec<_> = device.modes.iter().map(|m| m.name.as_str()).collect();
            format!("modo {name} não existe (modos: {})", names.join(", "))
        })?,
        None if off => device.mode_index("Off").or(device.mode_index("Direct")).unwrap_or(device.active_mode),
        None if color.is_some() => device.mode_index("Static").or(device.mode_index("Direct")).unwrap_or(device.active_mode),
        None => device.active_mode,
    };
    let mut mode = device.modes.get(mode_index).cloned().ok_or("modo atual desconhecido")?;
    let hardware_brightness = mode.flags & HAS_BRIGHTNESS != 0;
    if let (Some(b), true) = (brightness, hardware_brightness) {
        mode.brightness = scale(b, mode.brightness_min, mode.brightness_max);
    }
    if let (Some(s), true) = (percent(input, "speed"), mode.flags & HAS_SPEED != 0) {
        mode.speed = scale(s, mode.speed_min, mode.speed_max);
    }
    let rgb = if off { Some([0, 0, 0]) } else { color };
    let rgb = rgb.map(|[r, g, b]| {
        let dim = |c: u8| if hardware_brightness { c } else { scale(brightness.unwrap_or(100), 0, c as u32) as u8 };
        [dim(r), dim(g), dim(b), 0]
    });
    if let (Some(c), COLOR_MODE_SPECIFIC) = (rgb, mode.color_mode) {
        mode.colors.iter_mut().for_each(|x| *x = c);
    }

    let mut packet = Vec::new();
    mode.write(client.version, &mut packet);
    let mut data = (packet.len() as u32 + 8).to_le_bytes().to_vec();
    data.extend_from_slice(&(mode_index as i32).to_le_bytes());
    data.extend_from_slice(&packet);
    client.send(index, UPDATE_MODE, &data)?;

    if let (Some(c), COLOR_PER_LED) = (rgb, mode.color_mode) {
        let mut data = ((6 + 4 * device.leds) as u32).to_le_bytes().to_vec();
        data.extend_from_slice(&(device.leds as u16).to_le_bytes());
        (0..device.leds).for_each(|_| data.extend_from_slice(&c));
        client.send(index, UPDATE_LEDS, &data)?;
    }

    let mut note = format!("modo {}", mode.name);
    if brightness.is_some() && !hardware_brightness && rgb.is_none() {
        note += " (sem brilho por hardware: informe uma cor para escurecer)";
    }
    Ok(note)
}

fn list() -> Result<String, String> {
    let devices = Client::connect()?.devices()?;
    if devices.is_empty() {
        return Ok("O OpenRGB não encontrou nenhum dispositivo RGB.".into());
    }
    Ok(devices
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let modes: Vec<_> = d.modes.iter().map(|m| m.name.as_str()).collect();
            let active = d.modes.get(d.active_mode).map_or("?", |m| m.name.as_str());
            format!("#{i} {} ({}), {} LEDs, modo atual: {active}; modos: {}", d.name, d.kind, d.leds, modes.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn set(input: &Value) -> Result<String, String> {
    let mut client = Client::connect()?;
    let devices = client.devices()?;
    let query = opt(input, "device");
    let targets: Vec<_> = devices.iter().enumerate().filter(|(i, d)| query.map_or(true, |q| d.matches(*i, q))).collect();
    if targets.is_empty() {
        return Err(format!("Nenhum dispositivo corresponde a \"{}\". Use rgb_devices para ver a lista.", query.unwrap_or_default()));
    }
    Ok(targets
        .into_iter()
        .map(|(i, d)| match apply(&mut client, i as u32, d, input) {
            Ok(note) => format!("{}: {note}", d.name),
            Err(e) => format!("{}: erro, {e}", d.name),
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "rgb_devices",
        description: "Lista os dispositivos RGB do PC vistos pelo OpenRGB (memória RAM, teclado etc.) com índice, tipo, quantidade de LEDs, modo atual e modos/efeitos disponíveis.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| Level::Safe,
        describe: |_| "Vendo as luzes RGB".into(),
        run: |_| list(),
    },
    Tool {
        name: "rgb_set",
        description: "Muda as luzes RGB pelo OpenRGB: cor, efeito (modo), brilho e velocidade, em um dispositivo ou em todos. Sem mode e com color, usa o modo Static (ou Direct). color \"off\" apaga. Os nomes de modo vêm de rgb_devices (ex.: Static, Breathing, Rainbow, Spectrum Cycle).",
        schema: || json!({
            "type": "object",
            "properties": {
                "device": { "type": "string", "description": "Índice, parte do nome ou tipo (ex.: 0, ram, memória, teclado). Omitir = todos" },
                "color": { "type": "string", "description": "#RRGGBB ou off" },
                "mode": { "type": "string", "description": "Nome do modo/efeito, como listado em rgb_devices" },
                "brightness": { "type": "integer", "minimum": 0, "maximum": 100 },
                "speed": { "type": "integer", "minimum": 0, "maximum": 100 },
            },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| {
            let what = opt(i, "device").unwrap_or("todas as luzes");
            match (opt(i, "mode"), opt(i, "color")) {
                (Some(m), _) => format!("RGB: {what} em {m}"),
                (None, Some(c)) => format!("RGB: {what} em {c}"),
                _ => format!("Ajustando RGB: {what}"),
            }
        },
        run: set,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_round_trips() {
        let mode = Mode {
            name: "Static".into(),
            value: 1,
            flags: HAS_BRIGHTNESS,
            speed_min: 4,
            speed_max: 0,
            brightness_min: 0,
            brightness_max: 255,
            colors_min: 1,
            colors_max: 1,
            speed: 2,
            brightness: 128,
            direction: 0,
            color_mode: COLOR_MODE_SPECIFIC,
            colors: vec![[255, 0, 0, 0]],
        };
        for version in [0, 3, 4] {
            let mut bytes = Vec::new();
            mode.write(version, &mut bytes);
            let parsed = Mode::parse(&mut Reader::new(&bytes), version).unwrap();
            let expected = if version >= 3 { mode.clone() } else { Mode { brightness_min: 0, brightness_max: 0, brightness: 0, ..mode.clone() } };
            assert_eq!(parsed, expected);
        }
    }

    /// Needs a running OpenRGB server: `RGB_SET='{"color":"#00ff00"}' cargo test live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live() {
        println!("{}", list().unwrap());
        if let Ok(input) = std::env::var("RGB_SET") {
            println!("{}", set(&serde_json::from_str(&input).unwrap()).unwrap());
        }
    }

    #[test]
    fn colors_and_scaling() {
        assert_eq!(parse_color("#FF8000").unwrap(), [255, 128, 0]);
        assert!(parse_color("red").is_err());
        assert_eq!(scale(50, 0, 255), 127);
        assert_eq!(scale(100, 4, 0), 0);
        assert_eq!(scale(0, 4, 0), 4);
    }
}
