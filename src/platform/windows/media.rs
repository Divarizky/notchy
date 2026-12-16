//! Media Windows: polling SMTC (Spotify, browser, dll) + kontrol.
use crate::{
    media::{self, Art, Track, Tracker, ART},
    state::{Cmd, State},
};
use std::{sync::mpsc::Receiver, thread, time::Duration};
use windows::{
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapBounds, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
        ColorManagementMode, ExifOrientationMode,
    },
    Media::Control::{
        GlobalSystemMediaTransportControlsSessionMediaProperties as Props,
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PStatus,
    },
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

/// Jumlah poll gagal beruntun (x500 ms) sebelum tampilan dikosongkan.
const CLEAR_AFTER: u32 = 6;

/// Build release tidak punya konsol, jadi catat ke %TEMP%\notchy.log.
fn log(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("notchy.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "{t} SMTC: {msg}");
    }
}

/// Thread polling SMTC + terima perintah kontrol.
pub fn spawn(state: State, rx: Receiver<Cmd>) {
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut tracker = Tracker::default();
        // SMTC sering gagal/kosong sesaat (ganti lagu, app update sesi): baru kosongkan tampilan
        // setelah gagal beruntun, supaya lagu tidak hilang-timbul.
        let mut fails = 0u32;
        // Manager dibuat sekali: RequestAsync tiap poll menumpuk ribuan thread RPC (RAM 1 GB+).
        let mut mgr: Option<Manager> = None;
        let mut last_app = String::new();
        loop {
            let err = poll_once(&mut mgr, &mut last_app, &state, &rx, &mut tracker).err().map(|e| e.to_string());
            match err {
                None => fails = 0,
                Some(e) => {
                    fails = fails.saturating_add(1);
                    if fails == CLEAR_AFTER {
                        log(&e);
                        tracker.clear(&state);
                    }
                    // ~1x per menit selama gagal, kalau-kalau layanan SMTC restart
                    if fails % 120 == CLEAR_AFTER {
                        mgr = None;
                    }
                }
            }
            thread::sleep(Duration::from_millis(500));
        }
    });
}

fn poll_once(
    cache: &mut Option<Manager>,
    last_app: &mut String,
    state: &State,
    rx: &Receiver<Cmd>,
    tracker: &mut Tracker,
) -> windows::core::Result<()> {
    let mgr = match cache {
        Some(m) => m.clone(),
        None => cache.insert(Manager::RequestAsync()?.join()?).clone(),
    };
    // GetCurrentSession() hanya "session aktif menurut OS": bisa null atau sesi lain (tab browser
    // paused) walau Spotify sedang play. Urutan: current kalau Playing, sesi Playing lain, sesi yang
    // terakhir dipakai (supaya pause tidak melompat ke app lain), current, pertama.
    let playing = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == PStatus::Playing);
    let app = |s: &Session| s.SourceAppUserModelId().map(|a| a.to_string()).unwrap_or_default();
    let current = mgr.GetCurrentSession().ok();
    let sessions: Vec<Session> = mgr.GetSessions()?.into_iter().collect();
    let session = current
        .clone()
        .filter(&playing)
        .or_else(|| sessions.iter().find(|s| playing(s)).cloned())
        .or_else(|| sessions.iter().find(|s| app(s) == *last_app).cloned())
        .or(current)
        .or_else(|| sessions.first().cloned());
    let Some(session) = session else {
        return Err(windows::core::Error::new(windows::core::HRESULT(0x8000000Au32 as i32), "tidak ada sesi media"));
    };
    *last_app = app(&session);

    while let Ok(cmd) = rx.try_recv() {
        let _ = match cmd {
            Cmd::PlayPause => session.TryTogglePlayPauseAsync()?.join(),
            Cmd::Next => session.TrySkipNextAsync()?.join(),
            Cmd::Prev => session.TrySkipPreviousAsync()?.join(),
            Cmd::Seek(ms) => session.TryChangePlaybackPositionAsync(ms.max(0) * 10_000)?.join(),
        };
    }

    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = props.Title().map(|t| t.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|t| t.to_string()).unwrap_or_default();
    let playing = session.GetPlaybackInfo()?.PlaybackStatus()? == PStatus::Playing;
    // Position dari SMTC bisa basi (app hanya update saat state berubah):
    // tambahkan selisih waktu sejak LastUpdatedTime (FILETIME, 100ns sejak 1601).
    // Timeline opsional (Spotify kadang tidak mengisi): jangan sampai gagal membuang seluruh lagu.
    let tl = session.GetTimelineProperties().ok();
    let last = tl.as_ref().and_then(|t| t.LastUpdatedTime().ok()).map_or(0, |t| t.UniversalTime);
    let now_ft = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() / 100)
        .unwrap_or(0) as i64)
        + 116_444_736_000_000_000;
    let drift = if playing && last > 0 { ((now_ft - last) / 10_000).clamp(0, 6 * 3_600_000) } else { 0 };
    let pos_ms = tl.as_ref().and_then(|t| t.Position().ok()).map_or(0, |t| t.Duration / 10_000) + drift;
    let dur_ms = tl.as_ref().and_then(|t| t.EndTime().ok()).map_or(0, |t| t.Duration / 10_000);

    // Judul kosong = metadata belum siap; perlakukan sebagai gagal sesaat.
    if title.is_empty() {
        return Err(windows::core::Error::new(windows::core::HRESULT(0x8000000Au32 as i32), "judul kosong"));
    }

    tracker.publish(state, &Track { title, artist, playing, pos_ms, dur_ms }, || load_art(&props).ok());
    Ok(())
}

/// Ambil thumbnail dari SMTC, crop tengah jadi kotak 128px (RGBA premultiplied) + warna rata-rata.
fn load_art(props: &Props) -> windows::core::Result<Art> {
    const S: u32 = ART;
    let stream = props.Thumbnail()?.OpenReadAsync()?.join()?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (dec.PixelWidth()?, dec.PixelHeight()?);
    let m = w.min(h).max(1);
    let (sw, sh) = ((w * S).div_ceil(m), (h * S).div_ceil(m));
    let tf = BitmapTransform::new()?;
    tf.SetScaledWidth(sw)?;
    tf.SetScaledHeight(sh)?;
    tf.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    tf.SetBounds(BitmapBounds { X: (sw - S) / 2, Y: (sh - S) / 2, Width: S, Height: S })?;
    let pd = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Premultiplied,
            &tf,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?;
    let data = pd.DetachPixelData()?;
    media::finish_art(&data).ok_or_else(windows::core::Error::empty)
}
