//! HID++ 2.x framing. Protocol facts and source provenance: docs/research.md.
use anyhow::{Result, bail, ensure};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub enum Reply {
    Ignore,
    Data(Vec<u8>),
    Error(u8),
}

pub fn frame(
    report: u8,
    device: u8,
    feature: u8,
    function: u8,
    tag: u8,
    params: &[u8],
) -> Result<Vec<u8>> {
    let size = match report {
        0x10 => 7,
        0x11 => 20,
        _ => bail!("unsupported HID++ report ID"),
    };
    ensure!(
        function < 16 && (1..=15).contains(&tag),
        "invalid function/software ID"
    );
    ensure!(
        params.len() <= size - 4,
        "parameters exceed report capacity"
    );
    let mut out = vec![0; size];
    out[..4].copy_from_slice(&[report, device, feature, function << 4 | tag]);
    out[4..4 + params.len()].copy_from_slice(params);
    Ok(out)
}

pub fn classify(bytes: &[u8], device: u8, feature: u8, function: u8, tag: u8) -> Reply {
    let size = match bytes.first() {
        Some(0x10) => 7,
        Some(0x11) => 20,
        _ => return Reply::Ignore,
    };
    // Some directly connected Bluetooth devices answer address 0 to address 0xff.
    if bytes.len() < size || (bytes[1] != device && !(device == 0xff && bytes[1] == 0)) {
        return Reply::Ignore;
    }
    let command = function << 4 | tag;
    if matches!(bytes[2], 0xff | 0x8f) {
        return if bytes[3] == feature && bytes[4] == command {
            Reply::Error(bytes[5])
        } else {
            Reply::Ignore
        };
    }
    if bytes[2] == feature && bytes[3] == command {
        Reply::Data(bytes[4..size].to_vec())
    } else {
        Reply::Ignore
    }
}

/// Only control reports cross this boundary; callers never log raw input buffers.
pub trait ReportIo {
    fn write(&self, packet: &[u8]) -> Result<usize>;
    fn read(&self, buffer: &mut [u8], timeout_ms: i32) -> Result<usize>;
}
impl ReportIo for hidapi::HidDevice {
    fn write(&self, packet: &[u8]) -> Result<usize> {
        let written = self.write(packet)?;
        // hidapi 2.6.7 windows-native returns 0 on synchronous WriteFile success,
        // or the padded OutputReportByteLength after overlapped completion.
        #[cfg(target_os = "windows")]
        return Ok(normalize_windows_write_len(written, packet.len()));
        #[cfg(not(target_os = "windows"))]
        Ok(written)
    }
    fn read(&self, buffer: &mut [u8], timeout_ms: i32) -> Result<usize> {
        Ok(self.read_timeout(buffer, timeout_ms)?)
    }
}

#[cfg(any(target_os = "windows", test))]
fn normalize_windows_write_len(written: usize, requested: usize) -> usize {
    if written == 0 || written >= requested {
        requested
    } else {
        written
    }
}

pub struct Client<T> {
    io: T,
    device: u8,
    report: u8,
    tag: u8,
}
impl<T: ReportIo> Client<T> {
    pub fn new(io: T, device: u8, report: u8) -> Result<Self> {
        ensure!(
            device == 255 || (1..=6).contains(&device),
            "device index must be 255 (direct) or receiver slot 1..6"
        );
        frame(report, device, 0, 0, 1, &[])?;
        Ok(Self {
            io,
            device,
            report,
            tag: 0,
        })
    }
    pub fn request(&mut self, feature: u8, function: u8, params: &[u8]) -> Result<Vec<u8>> {
        self.tag = self.tag % 15 + 1;
        let packet = frame(
            self.report,
            self.device,
            feature,
            function,
            self.tag,
            params,
        )?;
        ensure!(self.io.write(&packet)? == packet.len(), "short HID++ write");
        let deadline = Instant::now() + Duration::from_millis(700);
        let mut buffer = [0; 64];
        while Instant::now() < deadline {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 100) as i32;
            let n = self.io.read(&mut buffer, remaining)?;
            match classify(&buffer[..n], self.device, feature, function, self.tag) {
                Reply::Data(data) => return Ok(data),
                Reply::Error(code) => bail!(
                    "HID++ rejected index {feature:#04x}, function {function}: error {code:#04x}"
                ),
                Reply::Ignore => (),
            }
        }
        bail!("HID++ response timeout (not evidence that a feature is unsupported)")
    }
    pub fn feature(&mut self, id: u16) -> Result<Option<u8>> {
        let reply = self.request(0, 0, &[(id >> 8) as u8, id as u8, 0])?;
        Ok((reply[0] != 0).then_some(reply[0]))
    }
    /// One write, no retry and no claim of arrival. Disconnect can prevent a reply.
    pub fn switch_once(&mut self, feature: u8, host_zero_based: u8) -> Result<()> {
        ensure!(feature != 0, "ChangeHost must be resolved before switching");
        self.tag = self.tag % 15 + 1;
        let packet = frame(
            self.report,
            self.device,
            feature,
            1,
            self.tag,
            &[host_zero_based],
        )?;
        ensure!(
            self.io.write(&packet)? == packet.len(),
            "short switch write; outcome unknown, do not retry automatically"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_windows_write_len;
    #[test]
    fn windows_native_sync_and_padded_writes_are_normalized_but_short_writes_are_not() {
        assert_eq!(normalize_windows_write_len(0, 20), 20);
        assert_eq!(normalize_windows_write_len(20, 7), 7);
        assert_eq!(normalize_windows_write_len(20, 20), 20);
        assert_eq!(normalize_windows_write_len(3, 20), 3);
    }
}
