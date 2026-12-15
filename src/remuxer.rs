use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::mem::ManuallyDrop;
use std::path::Path;

use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFTransform, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFShutdown, MFStartup, MFTEnumEx, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFT_CATEGORY_AUDIO_ENCODER, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO,
    MFSTARTUP_NOSOCKET, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_USER_DATA, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

use crate::config::{ContainerFormat, VideoCodec};
use crate::ring_buffer::{EncodedPacket, PacketTrack};

const MF_MEDIATYPE_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
pub const MIX_TRACK_NAME: &str = "Rewind Mix";

pub fn is_mix_track_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("Master Mix") || name.eq_ignore_ascii_case(MIX_TRACK_NAME)
}

#[derive(Debug, Clone)]
pub struct Mp4Metadata {
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub track_count: usize,
}

#[derive(Debug, Clone)]
struct MuxedSample {
    offset: u64,
    size: u32,
    duration_ticks: u32,
    cts_offset: i32,
    is_sync: bool,
}

#[derive(Default)]
struct VideoCodecParams {
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    vps: Vec<Vec<u8>>,
}

/// Converts one encoder packet into an MP4 sample (length-prefixed NAL units,
/// or raw AV1 OBUs), harvesting codec config NALs along the way.
fn convert_video_sample(
    codec: VideoCodec,
    data: &[u8],
    params: &mut VideoCodecParams,
    keyframe: bool,
) -> Option<(Vec<u8>, bool)> {
    let mut mp4_sample = Vec::with_capacity(data.len() + 16);
    let mut is_sync = keyframe;

    if codec == VideoCodec::Av1 {
        mp4_sample.extend_from_slice(data);
    } else {
        let nals = split_annex_b_nals(data);
        if nals.is_empty() {
            mp4_sample.extend_from_slice(&(data.len() as u32).to_be_bytes());
            mp4_sample.extend_from_slice(data);
        } else {
            for nal in nals {
                if nal.is_empty() {
                    continue;
                }
                match codec {
                    VideoCodec::H264 => {
                        let nal_type = nal[0] & 0x1F;
                        if nal_type == 7 && params.sps.is_empty() {
                            params.sps.push(nal.to_vec());
                        } else if nal_type == 8 && params.pps.is_empty() {
                            params.pps.push(nal.to_vec());
                        } else {
                            if nal_type == 5 {
                                is_sync = true;
                            }
                            mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                            mp4_sample.extend_from_slice(nal);
                        }
                    }
                    VideoCodec::Hevc => {
                        let nal_type = (nal[0] >> 1) & 0x3F;
                        if nal_type == 32 && params.vps.is_empty() {
                            params.vps.push(nal.to_vec());
                        } else if nal_type == 33 && params.sps.is_empty() {
                            params.sps.push(nal.to_vec());
                        } else if nal_type == 34 && params.pps.is_empty() {
                            params.pps.push(nal.to_vec());
                        } else {
                            if (19..=21).contains(&nal_type) {
                                is_sync = true;
                            }
                            mp4_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                            mp4_sample.extend_from_slice(nal);
                        }
                    }
                    VideoCodec::Av1 => {}
                }
            }
        }
    }

    if mp4_sample.is_empty() {
        None
    } else {
        Some((mp4_sample, is_sync))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn mux_packets_to_file(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    container: ContainerFormat,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let vpath = crate::win_ffi::verbatim_path(path);
    if let Some(parent) = vpath.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            if e.raw_os_error() == Some(206) || path.as_os_str().len() >= 240 {
                "path too long — choose a shorter clips folder".to_owned()
            } else {
                format!("create_dir_all failed: {e}")
            }
        })?;
    }
    let res = match container {
        ContainerFormat::Mp4 => mux_packets_to_mp4(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
        ),
        ContainerFormat::Mkv => mux_packets_to_mkv(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
        ),
    };
    res.map_err(|e| {
        if path.as_os_str().len() >= 240 && e.contains("206") {
            "path too long — choose a shorter clips folder".to_owned()
        } else {
            e
        }
    })
}

pub fn mux_packets_to_mp4(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let mut video_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video)
        .collect();
    if video_pkts.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video_pkts.sort_by_key(|p| p.pts_100ns);
    let raw_game_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::GameAudio)
        .collect();
    let raw_voice_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::VoiceAudio)
        .collect();
    let raw_music_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::MusicAudio)
        .collect();
    let raw_mic_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::MicAudio)
        .collect();
    let (v_start, total_frames) = video_timeline_span(&video_pkts);
    let game_pcm = if raw_game_pkts.is_empty() {
        Vec::new()
    } else {
        place_track_on_timeline(&raw_game_pkts, v_start, total_frames)
    };
    let voice_pcm = if raw_voice_pkts.is_empty() {
        Vec::new()
    } else {
        place_track_on_timeline(&raw_voice_pkts, v_start, total_frames)
    };
    let music_pcm = if raw_music_pkts.is_empty() {
        Vec::new()
    } else {
        place_track_on_timeline(&raw_music_pkts, v_start, total_frames)
    };
    let mic_pcm = if raw_mic_pkts.is_empty() {
        Vec::new()
    } else {
        place_track_on_timeline(&raw_mic_pkts, v_start, total_frames)
    };
    let master_pcm = mix_pcm_layers(&[
        game_pcm.as_slice(),
        voice_pcm.as_slice(),
        music_pcm.as_slice(),
        mic_pcm.as_slice(),
    ]);

    let mut vparams = VideoCodecParams::default();
    let mut converted_video: Vec<(Vec<u8>, u32, bool)> = Vec::with_capacity(video_pkts.len());

    let video_timescale = 90_000_u32;
    let _default_frame_ticks = (video_timescale / fps.max(1)).max(1);
    let mut prev_vid_ticks: u64 = 0;

    for (idx, vp) in video_pkts.iter().enumerate() {
        let next_end_rel_100ns = if idx + 1 < video_pkts.len() {
            (video_pkts[idx + 1].pts_100ns - v_start).max(0) as u64
        } else {
            ((vp.pts_100ns - v_start).max(0) + vp.duration_100ns.max(50_000)) as u64
        };
        let target_ticks =
            ((next_end_rel_100ns as u128 * video_timescale as u128 + 5_000_000) / 10_000_000) as u64;
        let ticks = target_ticks
            .saturating_sub(prev_vid_ticks)
            .max(1)
            .min(u32::MAX as u64) as u32;

        if let Some((mp4_sample, is_sync)) =
            convert_video_sample(codec, &vp.data, &mut vparams, vp.is_idr_keyframe)
        {
            prev_vid_ticks += ticks as u64;
            converted_video.push((mp4_sample, ticks, is_sync));
        }
    }

    if converted_video.is_empty() {
        return Err("Video packets produced zero MP4 samples".to_owned());
    }

struct RemuxTmpGuard(Option<std::path::PathBuf>);
impl Drop for RemuxTmpGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

    let tmp_path = path.with_extension("mp4.tmp");
    let mut tmp_guard = RemuxTmpGuard(Some(tmp_path.clone()));
    let mut f = BufWriter::new(File::create(&tmp_path).map_err(|e| format!("create tmp mp4: {e}"))?);

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| format!("write ftyp: {e}"))?;

    let mdat_pos = begin_mdat(&mut f)?;

    let mut vid_samples = Vec::with_capacity(converted_video.len());
    let mut vid_total_ticks: u64 = 0;
    for (data, ticks, is_sync) in &converted_video {
        let off = f.stream_position().map_err(|e| e.to_string())?;
        f.write_all(data).map_err(|e| e.to_string())?;
        vid_samples.push(MuxedSample {
            offset: off,
            size: data.len() as u32,
            duration_ticks: *ticks,
            cts_offset: 0,
            is_sync: *is_sync,
        });
        vid_total_ticks += *ticks as u64;
    }

    let audio_timescale = 48_000_u32;
    struct MuxedAudioTrack {
        name: &'static [u8],
        samples: Vec<MuxedSample>,
        total_ticks: u64,
        stsd: Vec<u8>,
        enabled: bool,
        alternate_group: u16,
    }
    let mut audio_tracks_out: Vec<MuxedAudioTrack> = Vec::new();
    if !master_pcm.is_empty() {
        let (samples, total_ticks, stsd) = write_encoded_audio_pcm_bitrate(&mut f, &master_pcm, 24_000)?;
        if !samples.is_empty() {
            audio_tracks_out.push(MuxedAudioTrack {
                name: MIX_TRACK_NAME.as_bytes(),
                samples,
                total_ticks,
                stsd,
                enabled: true,
                alternate_group: 0,
            });
        }
    }
    if separate_audio_tracks {
        for (name, pcm, bps) in [
            (b"Game Audio".as_slice(), &game_pcm, 24_000_u32),
            (b"Voice".as_slice(), &voice_pcm, 16_000_u32),
            (b"Music".as_slice(), &music_pcm, 16_000_u32),
            (b"Microphone".as_slice(), &mic_pcm, 16_000_u32),
        ] {
            if !pcm.is_empty() {
                let (samples, total_ticks, stsd) = write_encoded_audio_pcm_bitrate(&mut f, pcm, bps)?;
                if !samples.is_empty() {
                    audio_tracks_out.push(MuxedAudioTrack {
                        name,
                        samples,
                        total_ticks,
                        stsd,
                        enabled: false,
                        alternate_group: 1,
                    });
                }
            }
        }
    }

    finish_mdat(&mut f, mdat_pos)?;

    let movie_timescale = 1000_u32;
    let movie_dur_ms = ((vid_total_ticks * movie_timescale as u64) / video_timescale as u64).max(1) as u32;

    let mut moov_body = Vec::new();
    let next_track_id = 2 + audio_tracks_out.len() as u32;
    moov_body.extend_from_slice(&build_mvhd(movie_timescale, movie_dur_ms, next_track_id));

    let v_stsd = build_video_stsd(codec, width, height, &vparams.vps, &vparams.sps, &vparams.pps);
    moov_body.extend_from_slice(&build_video_trak(
        1,
        movie_dur_ms,
        video_timescale,
        vid_total_ticks as u32,
        width,
        height,
        &v_stsd,
        &vid_samples,
    ));

    for (idx, tr) in audio_tracks_out.iter().enumerate() {
        let dur_ms = ((tr.total_ticks * movie_timescale as u64) / audio_timescale as u64).max(1) as u32;
        moov_body.extend_from_slice(&build_audio_trak(
            (idx + 2) as u32,
            dur_ms,
            audio_timescale,
            tr.total_ticks as u32,
            &tr.stsd,
            &tr.samples,
            tr.name,
            tr.enabled,
            tr.alternate_group,
        ));
    }

    write_box(&mut f, *b"moov", &moov_body).map_err(|e| format!("write moov: {e}"))?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    if path.exists() {
        return Err(format!("Output file already exists: {}", path.display()));
    }
    fs::rename(&tmp_path, path).map_err(|e| format!("rename mp4: {e}"))?;
    tmp_guard.0 = None;
    Ok(())
}

fn video_timeline_span(video_pkts: &[&EncodedPacket]) -> (i64, usize) {
    let v_start = video_pkts
        .iter()
        .map(|p| p.pts_100ns)
        .min()
        .unwrap_or(0);
    let v_end = video_pkts
        .iter()
        .map(|p| p.pts_100ns.saturating_add(p.duration_100ns))
        .max()
        .unwrap_or(v_start);
    let span_100ns = (v_end - v_start).max(100_000);
    let total_frames = (((span_100ns as i128 * 48_000) / 10_000_000) as usize).max(480);
    (v_start, total_frames)
}

fn place_track_on_timeline(pkts: &[&EncodedPacket], v_start: i64, total_frames: usize) -> Vec<u8> {
    let mut buf = vec![0_u8; total_frames * 4];
    let mut cursor_frame = 0_usize;
    let mut initialized = false;
    for p in pkts {
        if p.pts_100ns + p.duration_100ns <= v_start {
            continue;
        }
        let raw_frames = p.data.len() / 4;
        if raw_frames == 0 {
            continue;
        }
        let skip_frames = if p.pts_100ns < v_start {
            ((((v_start - p.pts_100ns) as i128) * 48_000) / 10_000_000) as usize
        } else {
            0
        };
        if skip_frames >= raw_frames {
            continue;
        }
        let pkt_frames = raw_frames - skip_frames;
        let rel_100ns = (p.pts_100ns - v_start).max(0);
        let target_frame = ((rel_100ns as i128 * 48_000) / 10_000_000) as usize;
        if !initialized || (target_frame as isize - cursor_frame as isize).abs() > 48 {
            cursor_frame = target_frame;
            initialized = true;
        }
        if cursor_frame >= total_frames {
            break;
        }
        let copy_frames = pkt_frames.min(total_frames - cursor_frame);
        let src_start = skip_frames * 4;
        let dst_start = cursor_frame * 4;
        let copy_bytes = copy_frames * 4;
        buf[dst_start..dst_start + copy_bytes].copy_from_slice(&p.data[src_start..src_start + copy_bytes]);
        cursor_frame += copy_frames;
    }
    buf
}

fn mix_pcm_layers(layers: &[&[u8]]) -> Vec<u8> {
    let max_len = layers.iter().map(|l| l.len()).max().unwrap_or(0) & !3;
    if max_len == 0 {
        return Vec::new();
    }
    let mut accum = vec![0_i32; max_len / 2];
    let mut max_abs = 0_i32;
    for layer in layers {
        let usable = layer.len().min(max_len) & !1;
        for (idx, ch) in layer[..usable].as_chunks::<2>().0.iter().enumerate() {
            let v = accum[idx] + i16::from_le_bytes([ch[0], ch[1]]) as i32;
            accum[idx] = v;
            let a = v.abs();
            if a > max_abs {
                max_abs = a;
            }
        }
    }
    let scale = if max_abs > i16::MAX as i32 {
        i16::MAX as f32 / max_abs as f32
    } else {
        1.0_f32
    };
    let mut out = vec![0_u8; max_len];
    for (idx, dst) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let scaled = if scale < 1.0 {
            (accum[idx] as f32 * scale).round() as i32
        } else {
            accum[idx]
        };
        let s = scaled.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let b = s.to_le_bytes();
        dst[0] = b[0];
        dst[1] = b[1];
    }
    out
}

fn write_encoded_audio_pcm_bitrate<W: Write + Seek>(
    f: &mut W,
    pcm_all: &[u8],
    avg_bytes_per_sec: u32,
) -> Result<(Vec<MuxedSample>, u64, Vec<u8>), String> {
    if pcm_all.len() < 4 {
        return Ok((Vec::new(), 0, Vec::new()));
    }

    if let Some((aac_frames, asc)) = encode_pcm_to_aac_with_bitrate(pcm_all, avg_bytes_per_sec) {
        if !aac_frames.is_empty() {
            let mut out = Vec::with_capacity(aac_frames.len());
            let mut total_ticks = 0_u64;
            for frame in aac_frames {
                let off = f.stream_position().map_err(|e| e.to_string())?;
                f.write_all(&frame).map_err(|e| e.to_string())?;
                out.push(MuxedSample {
                    offset: off,
                    size: frame.len() as u32,
                    duration_ticks: 1024,
                    cts_offset: 0,
                    is_sync: true,
                });
                total_ticks += 1024;
            }
            return Ok((out, total_ticks, build_aac_stsd(&asc)));
        }
    }

    let mut out = Vec::new();
    let mut total_frames = 0_u64;
    for chunk in pcm_all.chunks(4096) {
        let frames = (chunk.len() / 4) as u32;
        if frames == 0 {
            continue;
        }
        let byte_len = (frames as usize) * 4;
        let off = f.stream_position().map_err(|e| e.to_string())?;
        f.write_all(&chunk[..byte_len]).map_err(|e| e.to_string())?;
        out.push(MuxedSample {
            offset: off,
            size: byte_len as u32,
            duration_ticks: frames,
            cts_offset: 0,
            is_sync: true,
        });
        total_frames += frames as u64;
    }
    Ok((out, total_frames, build_pcm_sowt_stsd()))
}

fn encode_pcm_to_aac(pcm_48k_stereo: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    encode_pcm_to_aac_with_bitrate(pcm_48k_stereo, 24_000)
}

fn encode_pcm_to_aac_with_bitrate(
    pcm_48k_stereo: &[u8],
    avg_bytes_per_sec: u32,
) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    if pcm_48k_stereo.len() < 4096 {
        return None;
    }
    unsafe {
        struct ComMfGuard(bool, bool);
        impl Drop for ComMfGuard {
            fn drop(&mut self) {
                unsafe {
                    if self.1 {
                        let _ = MFShutdown();
                    }
                    if self.0 {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                }
            }
        }
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut _guard = ComMfGuard(com_ok, false);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
        _guard.1 = true;

        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MF_MEDIATYPE_AUDIO,
            guidSubtype: MFAudioFormat_AAC,
        };
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0_u32;
        MFTEnumEx(
            MFT_CATEGORY_AUDIO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&out_info),
            &mut activates,
            &mut count,
        )
        .ok()?;

        if count == 0 || activates.is_null() {
            if !activates.is_null() {
                CoTaskMemFree(Some(activates as *const _));
            }
            return None;
        }

        let mut mft_opt: Option<IMFTransform> = None;
        for i in 0..count as usize {
            if mft_opt.is_none() {
                if let Some(act) = &*activates.add(i) {
                    mft_opt = act.ActivateObject::<IMFTransform>().ok();
                }
            }
            std::ptr::drop_in_place(activates.add(i));
        }
        CoTaskMemFree(Some(activates.cast()));

        let mft = mft_opt?;

        let res = (|| -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
            let in_mt = MFCreateMediaType().ok()?;
            in_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO).ok()?;
            in_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            in_mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 48_000 * 4).ok()?;
            mft.SetInputType(0, &in_mt, 0).ok()?;

            let out_mt = MFCreateMediaType().ok()?;
            out_mt.SetGUID(&MF_MT_MAJOR_TYPE, &MF_MEDIATYPE_AUDIO).ok()?;
            out_mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
            out_mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            out_mt
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, avg_bytes_per_sec)
                .ok()?;
            out_mt.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).ok()?;
            mft.SetOutputType(0, &out_mt, 0).ok()?;

            let mut asc = vec![0x11_u8, 0x90_u8];
            if let Ok(cur_out) = mft.GetOutputCurrentType(0) {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0_u32;
                if cur_out.GetAllocatedBlob(&MF_MT_USER_DATA, &mut ptr, &mut len).is_ok()
                    && !ptr.is_null()
                {
                    let slice = std::slice::from_raw_parts(ptr, len as usize);
                    if slice.len() > 12 {
                        asc = slice[12..].to_vec();
                    }
                    CoTaskMemFree(Some(ptr.cast()));
                }
            }

            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            let mut aac_frames = Vec::new();
            let chunk_bytes = 4096_usize;
            let mut pts_100ns = 0_i64;
            let frame_dur = (1024_i64 * 10_000_000) / 48_000;

            for chunk in pcm_48k_stereo.chunks(chunk_bytes) {
                let Ok(buf) = MFCreateMemoryBuffer(chunk.len() as u32) else { break };
                let mut ptr: *mut u8 = std::ptr::null_mut();
                if buf.Lock(&mut ptr, None, None).is_ok() && !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(chunk.as_ptr(), ptr, chunk.len());
                    let _ = buf.Unlock();
                    let _ = buf.SetCurrentLength(chunk.len() as u32);
                }
                if let Ok(sample) = MFCreateSample() {
                    let _ = sample.AddBuffer(&buf);
                    let _ = sample.SetSampleTime(pts_100ns);
                    let _ = sample.SetSampleDuration(frame_dur);
                    let _ = mft.ProcessInput(0, &sample, 0);
                    pts_100ns += frame_dur;
                }
                drain_aac_outputs(&mft, &mut aac_frames);
            }

            let _ = mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            drain_aac_outputs(&mft, &mut aac_frames);

            Some((aac_frames, asc))
        })();

        res
    }
}

unsafe fn drain_aac_outputs(mft: &IMFTransform, out: &mut Vec<Vec<u8>>) {
    let Ok(info) = mft.GetOutputStreamInfo(0) else { return };
    let mft_alloc = (info.dwFlags & 0x0000_0100) != 0;
    loop {
        let sample_opt = if mft_alloc {
            None
        } else {
            let Ok(s) = MFCreateSample() else { break };
            let Ok(b) = MFCreateMemoryBuffer(info.cbSize.max(8192)) else { break };
            let _ = s.AddBuffer(&b);
            Some(s)
        };
        let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample_opt),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0_u32;
        let res = mft.ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);
        if let Some(sample) = ManuallyDrop::into_inner(out_buf.pSample) {
            if res.is_ok() {
                if let Ok(buf) = sample.ConvertToContiguousBuffer() {
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut len = 0_u32;
                    if buf.Lock(&mut ptr, None, Some(&mut len)).is_ok() && !ptr.is_null() && len > 0
                    {
                        out.push(std::slice::from_raw_parts(ptr, len as usize).to_vec());
                        let _ = buf.Unlock();
                    }
                }
            }
        }
        let _ = ManuallyDrop::into_inner(out_buf.pEvents);
        match res {
            Ok(()) => continue,
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
            Err(_) => break,
        }
    }
}

fn mux_packets_to_mkv(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let mut video_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::Video)
        .collect();
    if video_pkts.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video_pkts.sort_by_key(|p| p.pts_100ns);
    let raw_game_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::GameAudio)
        .collect();
    let raw_voice_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::VoiceAudio)
        .collect();
    let raw_music_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::MusicAudio)
        .collect();
    let raw_mic_pkts: Vec<&EncodedPacket> = packets
        .iter()
        .filter(|p| p.track == PacketTrack::MicAudio)
        .collect();
    let (v_start, total_frames) = video_timeline_span(&video_pkts);
    let max_end_pts = video_pkts
        .iter()
        .map(|p| p.pts_100ns.saturating_add(p.duration_100ns))
        .max()
        .unwrap_or(v_start);
    let duration_ticks = (((max_end_pts.saturating_sub(v_start)).max(10_000)) as f64) / 1_000.0;

    let mut out = Vec::with_capacity(256 * 1024);

    let mut ebml = Vec::new();
    ebml_uint(&mut ebml, 0x4286, 1);
    ebml_uint(&mut ebml, 0x42F7, 1);
    ebml_uint(&mut ebml, 0x42F2, 4);
    ebml_uint(&mut ebml, 0x42F3, 8);
    ebml_str(&mut ebml, 0x4282, b"matroska");
    ebml_uint(&mut ebml, 0x4287, 4);
    ebml_uint(&mut ebml, 0x4285, 2);
    ebml_master(&mut out, 0x1A45DFA3, &ebml);

    let mut seg = Vec::new();

    let mut info = Vec::new();
    ebml_uint(&mut info, 0x2AD7B1, 100_000);
    ebml_str(&mut info, 0x4D80, b"Rewind Lossless Remuxer");
    ebml_str(&mut info, 0x5741, b"Rewind");
    ebml_f64(&mut info, 0x4489, duration_ticks);
    ebml_master(&mut seg, 0x1549A966, &info);

    let mut tracks = Vec::new();
    let codec_id = match codec {
        VideoCodec::Hevc => b"V_MPEGH/ISO/HEVC".as_slice(),
        VideoCodec::Av1 => b"V_AV1".as_slice(),
        VideoCodec::H264 => b"V_MPEG4/ISO/AVC".as_slice(),
    };
    let mut v_entry = Vec::new();
    ebml_uint(&mut v_entry, 0xD7, 1);
    ebml_uint(&mut v_entry, 0x73C5, 1);
    ebml_uint(&mut v_entry, 0x83, 1);
    ebml_str(&mut v_entry, 0x86, codec_id);
    ebml_uint(&mut v_entry, 0x23E383, (1_000_000_000 / fps.max(1)) as u64);
    let mut v_pix = Vec::new();
    ebml_uint(&mut v_pix, 0xB0, width as u64);
    ebml_uint(&mut v_pix, 0xBA, height as u64);
    ebml_master(&mut v_entry, 0xE0, &v_pix);
    ebml_master(&mut tracks, 0xAE, &v_entry);

    let track2_pcm = if !raw_game_pkts.is_empty()
        || !raw_voice_pkts.is_empty()
        || !raw_music_pkts.is_empty()
        || !raw_mic_pkts.is_empty()
    {
        let g = if raw_game_pkts.is_empty() {
            Vec::new()
        } else {
            place_track_on_timeline(&raw_game_pkts, v_start, total_frames)
        };
        let v = if raw_voice_pkts.is_empty() {
            Vec::new()
        } else {
            place_track_on_timeline(&raw_voice_pkts, v_start, total_frames)
        };
        let mu = if raw_music_pkts.is_empty() {
            Vec::new()
        } else {
            place_track_on_timeline(&raw_music_pkts, v_start, total_frames)
        };
        let m = if raw_mic_pkts.is_empty() {
            Vec::new()
        } else {
            place_track_on_timeline(&raw_mic_pkts, v_start, total_frames)
        };
        mix_pcm_layers(&[g.as_slice(), v.as_slice(), mu.as_slice(), m.as_slice()])
    } else {
        Vec::new()
    };
    let track3_pcm = if separate_audio_tracks && !raw_mic_pkts.is_empty() {
        place_track_on_timeline(&raw_mic_pkts, v_start, total_frames)
    } else {
        Vec::new()
    };

    enum MkvAudioEncoded {
        Aac { frames: Vec<Vec<u8>>, asc: Vec<u8> },
        Pcm(Vec<u8>),
    }
    let encode_mkv_audio = |pcm: Vec<u8>| -> Option<MkvAudioEncoded> {
        if pcm.len() < 4 {
            return None;
        }
        if let Some((frames, asc)) = encode_pcm_to_aac(&pcm) {
            if !frames.is_empty() {
                return Some(MkvAudioEncoded::Aac { frames, asc });
            }
        }
        Some(MkvAudioEncoded::Pcm(pcm))
    };

    let track2_audio = encode_mkv_audio(track2_pcm);
    let track3_audio = encode_mkv_audio(track3_pcm);

    if let Some(a) = &track2_audio {
        match a {
            MkvAudioEncoded::Aac { asc, .. } => {
                tracks.extend_from_slice(&build_mkv_aac_track(2, asc));
            }
            MkvAudioEncoded::Pcm(_) => {
                tracks.extend_from_slice(&build_mkv_audio_track(2));
            }
        }
    }
    if let Some(a) = &track3_audio {
        match a {
            MkvAudioEncoded::Aac { asc, .. } => {
                tracks.extend_from_slice(&build_mkv_aac_track(3, asc));
            }
            MkvAudioEncoded::Pcm(_) => {
                tracks.extend_from_slice(&build_mkv_audio_track(3));
            }
        }
    }
    ebml_master(&mut seg, 0x1654AE6B, &tracks);

    struct MkvBlock<'a> {
        rel_ticks: i64,
        track_num: u8,
        keyframe: bool,
        data: &'a [u8],
    }

    let extra_blocks = |a: &Option<MkvAudioEncoded>| -> usize {
        match a {
            Some(MkvAudioEncoded::Aac { frames, .. }) => frames.len(),
            Some(MkvAudioEncoded::Pcm(p)) => p.len() / 3840,
            None => 0,
        }
    };
    let mut blocks: Vec<MkvBlock<'_>> = Vec::with_capacity(
        video_pkts.len() + extra_blocks(&track2_audio) + extra_blocks(&track3_audio) + 4,
    );
    for vp in &video_pkts {
        blocks.push(MkvBlock {
            rel_ticks: (vp.pts_100ns.saturating_sub(v_start).max(0)) / 1_000,
            track_num: 1,
            keyframe: vp.is_idr_keyframe,
            data: &vp.data,
        });
    }
    for (track_num, audio) in [(2_u8, &track2_audio), (3_u8, &track3_audio)] {
        match audio {
            Some(MkvAudioEncoded::Aac { frames, .. }) => {
                for (idx, frame) in frames.iter().enumerate() {
                    blocks.push(MkvBlock {
                        rel_ticks: ((idx as i64) * 1024 * 10_000) / 48_000,
                        track_num,
                        keyframe: true,
                        data: frame.as_slice(),
                    });
                }
            }
            Some(MkvAudioEncoded::Pcm(pcm)) => {
                for (idx, chunk) in pcm.chunks(3840).enumerate() {
                    if chunk.len() < 4 {
                        continue;
                    }
                    blocks.push(MkvBlock {
                        rel_ticks: (idx as i64) * 200,
                        track_num,
                        keyframe: true,
                        data: chunk,
                    });
                }
            }
            None => {}
        }
    }
    blocks.sort_by_key(|b| (b.rel_ticks, b.track_num));

    let mut cluster = Vec::new();
    let mut cluster_start_ticks: i64 = 0;
    let mut cluster_open = false;

    for b in blocks {
        if !cluster_open || b.rel_ticks - cluster_start_ticks > 20_000 {
            if cluster_open {
                ebml_master(&mut seg, 0x1F43B675, &cluster);
                cluster.clear();
            }
            cluster_start_ticks = b.rel_ticks;
            ebml_uint(&mut cluster, 0xE7, cluster_start_ticks as u64);
            cluster_open = true;
        }
        let ts_ticks = (b.rel_ticks - cluster_start_ticks).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        let flags: u8 = if b.keyframe { 0x80 } else { 0x00 };
        let mut blk = Vec::with_capacity(4 + b.data.len());
        blk.push(0x80 | b.track_num);
        blk.extend_from_slice(&ts_ticks.to_be_bytes());
        blk.push(flags);
        blk.extend_from_slice(b.data);
        ebml_bin(&mut cluster, 0xA3, &blk);
    }
    if cluster_open {
        ebml_master(&mut seg, 0x1F43B675, &cluster);
    }
    ebml_master(&mut out, 0x18538067, &seg);

    let tmp_path = path.with_extension("mkv.tmp");
    struct MkvTmpGuard(Option<std::path::PathBuf>);
    impl Drop for MkvTmpGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = MkvTmpGuard(Some(tmp_path.clone()));
    fs::write(&tmp_path, out).map_err(|e| format!("write mkv: {e}"))?;
    if path.exists() {
        return Err(format!("Output file already exists: {}", path.display()));
    }
    fs::rename(&tmp_path, path).map_err(|e| format!("rename mkv: {e}"))?;
    tmp_guard.0 = None;
    Ok(())
}

fn build_mkv_aac_track(num: u64, asc: &[u8]) -> Vec<u8> {
    let mut a_entry = Vec::new();
    ebml_uint(&mut a_entry, 0xD7, num);
    ebml_uint(&mut a_entry, 0x73C5, num);
    ebml_uint(&mut a_entry, 0x83, 2);
    ebml_str(&mut a_entry, 0x86, b"A_AAC");
    if !asc.is_empty() {
        ebml_bin(&mut a_entry, 0x63A2, asc);
    }
    ebml_uint(&mut a_entry, 0x23E383, (1024_u64 * 1_000_000_000) / 48_000);
    let mut a_set = Vec::new();
    ebml_f64(&mut a_set, 0xB5, 48_000.0);
    ebml_uint(&mut a_set, 0x9F, 2);
    ebml_uint(&mut a_set, 0x6264, 16);
    ebml_master(&mut a_entry, 0xE1, &a_set);
    let mut wrap = Vec::new();
    ebml_master(&mut wrap, 0xAE, &a_entry);
    wrap
}

fn build_mkv_audio_track(num: u64) -> Vec<u8> {
    let mut a_entry = Vec::new();
    ebml_uint(&mut a_entry, 0xD7, num);
    ebml_uint(&mut a_entry, 0x73C5, num);
    ebml_uint(&mut a_entry, 0x83, 2);
    ebml_str(&mut a_entry, 0x86, b"A_PCM/INT/LIT");
    let mut a_set = Vec::new();
    ebml_f64(&mut a_set, 0xB5, 48_000.0);
    ebml_uint(&mut a_set, 0x9F, 2);
    ebml_uint(&mut a_set, 0x6264, 16);
    ebml_master(&mut a_entry, 0xE1, &a_set);
    let mut wrap = Vec::new();
    ebml_master(&mut wrap, 0xAE, &a_entry);
    wrap
}

fn ebml_id(buf: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    buf.extend_from_slice(&bytes[start..]);
}

fn ebml_vint_size(buf: &mut Vec<u8>, len: usize) {
    let v = len as u64;
    if v < 127 {
        buf.push(0x80 | v as u8);
    } else if v < 16383 {
        buf.extend_from_slice(&(0x4000_u16 | v as u16).to_be_bytes());
    } else if v < 2_097_151 {
        let bytes = (0x20_0000_u32 | v as u32).to_be_bytes();
        buf.extend_from_slice(&bytes[1..]);
    } else if v < 268_435_455 {
        buf.extend_from_slice(&(0x1000_0000_u32 | v as u32).to_be_bytes());
    } else {
        buf.extend_from_slice(&(0x0100_0000_0000_0000_u64 | v).to_be_bytes());
    }
}

fn ebml_master(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_id(buf, id);
    ebml_vint_size(buf, body.len());
    buf.extend_from_slice(body);
}

fn ebml_bin(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_master(buf, id, body);
}

fn ebml_str(buf: &mut Vec<u8>, id: u32, s: &[u8]) {
    ebml_master(buf, id, s);
}

fn ebml_uint(buf: &mut Vec<u8>, id: u32, val: u64) {
    let bytes = val.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_master(buf, id, &bytes[first..]);
}

fn ebml_f64(buf: &mut Vec<u8>, id: u32, val: f64) {
    ebml_master(buf, id, &val.to_be_bytes());
}

// ---------------------------------------------------------------------------
// MKV demuxing / remuxing
//
// The recording path writes MKV with Rewind's own muxer, which stores the raw
// encoder packets (annex-B for H.264/HEVC, OBUs for AV1) and leaves
// CodecPrivate empty on the video track. This demuxer targets exactly those
// files: it walks the EBML structure, collects track metadata and block
// references, and `remux_mkv_to_mp4` rebuilds a regular MP4 from them so the
// existing lossless trim/editor path keeps working.
// ---------------------------------------------------------------------------

struct MkvTrackInfo {
    number: u64,
    track_type: u8,
    codec_id: String,
    codec_private: Vec<u8>,
    default_duration_ns: u64,
    width: u32,
    height: u32,
}

struct MkvBlockRef {
    track: u64,
    timestamp_ticks: i64,
    keyframe: bool,
    offset: u64,
    len: u64,
}

struct MkvFileInfo {
    timestamp_scale_ns: u64,
    tracks: Vec<MkvTrackInfo>,
    blocks: Vec<MkvBlockRef>,
}

struct EbmlReader<R: Read + Seek> {
    inner: R,
    pos: u64,
}

impl<R: Read + Seek> EbmlReader<R> {
    fn new(inner: R) -> Self {
        Self { inner, pos: 0 }
    }

    fn read_exact_bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0_u8; n];
        self.inner
            .read_exact(&mut buf)
            .map_err(|e| format!("read mkv: {e}"))?;
        self.pos += n as u64;
        Ok(buf)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        let mut b = [0_u8; 1];
        self.inner
            .read_exact(&mut b)
            .map_err(|e| format!("read mkv: {e}"))?;
        self.pos += 1;
        Ok(b[0])
    }

    fn skip(&mut self, n: u64) -> Result<(), String> {
        if n == 0 {
            return Ok(());
        }
        let target = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "MKV element size overflow".to_owned())?;
        self.inner
            .seek(SeekFrom::Start(target))
            .map_err(|e| format!("seek mkv: {e}"))?;
        self.pos = target;
        Ok(())
    }

    /// Reads a raw EBML element ID (marker bits kept).
    fn read_id(&mut self) -> Result<Option<u32>, String> {
        let first = match self.read_u8() {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };
        let len = ebml_first_len(first).ok_or_else(|| "invalid EBML id".to_owned())?;
        if len > 4 {
            return Err("invalid EBML id length".to_owned());
        }
        let mut id = first as u32;
        for _ in 1..len {
            id = (id << 8) | self.read_u8()? as u32;
        }
        Ok(Some(id))
    }

    /// Reads an EBML size; `None` means the "unknown size" marker.
    fn read_size(&mut self) -> Result<Option<u64>, String> {
        let first = self.read_u8()?;
        let len = ebml_first_len(first).ok_or_else(|| "invalid EBML size".to_owned())?;
        let mask = 0xFF_u64 >> len;
        let mut value = (first as u64) & mask;
        let mut all_ones = value == mask;
        for _ in 1..len {
            let b = self.read_u8()?;
            value = (value << 8) | b as u64;
            all_ones = all_ones && b == 0xFF;
        }
        Ok(if all_ones { None } else { Some(value) })
    }
}

fn ebml_first_len(first: u8) -> Option<u32> {
    (0..8)
        .find(|bit| first & (0x80 >> bit) != 0)
        .map(|bit| bit as u32 + 1)
}

fn mkv_next_header<R: Read + Seek>(
    r: &mut EbmlReader<R>,
) -> Result<Option<(u32, Option<u64>, u64)>, String> {
    let Some(id) = r.read_id()? else {
        return Ok(None);
    };
    let size = r.read_size()?;
    Ok(Some((id, size, r.pos)))
}

fn read_ebml_uint<R: Read + Seek>(r: &mut EbmlReader<R>, size: u64) -> Result<u64, String> {
    if size > 8 {
        return Err("EBML uint too large".to_owned());
    }
    let bytes = r.read_exact_bytes(size as usize)?;
    Ok(bytes.iter().fold(0_u64, |acc, &b| (acc << 8) | b as u64))
}

fn parse_mkv_file(path: &Path) -> Result<MkvFileInfo, String> {
    let f = File::open(path).map_err(|e| format!("open mkv: {e}"))?;
    let file_len = f.metadata().map_err(|e| format!("stat mkv: {e}"))?.len();
    let mut r = EbmlReader::new(BufReader::with_capacity(256 * 1024, f));
    let mut info = MkvFileInfo {
        timestamp_scale_ns: 1_000_000,
        tracks: Vec::new(),
        blocks: Vec::new(),
    };
    let mut found_segment = false;
    while let Some((id, size, payload_pos)) = mkv_next_header(&mut r)? {
        if id == 0x18538067 {
            found_segment = true;
            let end = size
                .map(|s| payload_pos.saturating_add(s))
                .unwrap_or(file_len);
            parse_mkv_segment(&mut r, end, &mut info)?;
            if size.is_none() {
                break;
            }
        } else if let Some(s) = size {
            r.skip(s)?;
        } else {
            break;
        }
    }
    if !found_segment {
        return Err("not a Matroska file".to_owned());
    }
    Ok(info)
}

fn parse_mkv_segment<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    info: &mut MkvFileInfo,
) -> Result<(), String> {
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        match id {
            0x1549A966 => parse_mkv_info(r, elem_end, info)?,
            0x1654AE6B => parse_mkv_tracks(r, elem_end, info)?,
            0x1F43B675 => parse_mkv_cluster(r, elem_end, info)?,
            _ => r.skip(size)?,
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_info<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    info: &mut MkvFileInfo,
) -> Result<(), String> {
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        if id == 0x2AD7B1 {
            info.timestamp_scale_ns = read_ebml_uint(r, size)?.max(1);
        } else {
            r.skip(size)?;
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_tracks<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    info: &mut MkvFileInfo,
) -> Result<(), String> {
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        if id == 0xAE {
            let mut track = MkvTrackInfo {
                number: 0,
                track_type: 0,
                codec_id: String::new(),
                codec_private: Vec::new(),
                default_duration_ns: 0,
                width: 0,
                height: 0,
            };
            parse_mkv_track_entry(r, elem_end, &mut track)?;
            if track.number > 0 {
                info.tracks.push(track);
            }
        } else {
            r.skip(size)?;
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_track_entry<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    track: &mut MkvTrackInfo,
) -> Result<(), String> {
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        match id {
            0xD7 => track.number = read_ebml_uint(r, size)?,
            0x83 => track.track_type = read_ebml_uint(r, size)? as u8,
            0x86 => {
                let bytes = r.read_exact_bytes(size as usize)?;
                track.codec_id = String::from_utf8_lossy(&bytes).into_owned();
            }
            0x63A2 => track.codec_private = r.read_exact_bytes(size as usize)?,
            0x23E383 => track.default_duration_ns = read_ebml_uint(r, size)?,
            0xE0 => parse_mkv_video_entry(r, elem_end, track)?,
            _ => r.skip(size)?,
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_video_entry<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    track: &mut MkvTrackInfo,
) -> Result<(), String> {
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        match id {
            0xB0 => track.width = read_ebml_uint(r, size)? as u32,
            0xBA => track.height = read_ebml_uint(r, size)? as u32,
            _ => r.skip(size)?,
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_cluster<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    info: &mut MkvFileInfo,
) -> Result<(), String> {
    let mut cluster_ts: i64 = 0;
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        match id {
            0xE7 => cluster_ts = read_ebml_uint(r, size)? as i64,
            0xA3 => {
                let (track, rel_ts, keyframe, data_off, data_len) =
                    parse_mkv_block_header(r, elem_end, true)?;
                info.blocks.push(MkvBlockRef {
                    track,
                    timestamp_ticks: cluster_ts + rel_ts as i64,
                    keyframe,
                    offset: data_off,
                    len: data_len,
                });
            }
            0xA0 => parse_mkv_block_group(r, elem_end, cluster_ts, info)?,
            _ => r.skip(size)?,
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    Ok(())
}

fn parse_mkv_block_group<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    cluster_ts: i64,
    info: &mut MkvFileInfo,
) -> Result<(), String> {
    let mut block_idx: Option<usize> = None;
    let mut has_reference = false;
    while r.pos < end {
        let Some((id, size, payload_pos)) = mkv_next_header(r)? else {
            break;
        };
        let Some(size) = size else {
            return Err("unsupported MKV element with unknown size".to_owned());
        };
        let elem_end = payload_pos.saturating_add(size);
        match id {
            0xA1 => {
                let (track, rel_ts, _, data_off, data_len) =
                    parse_mkv_block_header(r, elem_end, false)?;
                info.blocks.push(MkvBlockRef {
                    track,
                    timestamp_ticks: cluster_ts + rel_ts as i64,
                    keyframe: true,
                    offset: data_off,
                    len: data_len,
                });
                block_idx = Some(info.blocks.len() - 1);
            }
            0xFB => has_reference = true,
            _ => r.skip(size)?,
        }
        if r.pos < elem_end {
            r.skip(elem_end - r.pos)?;
        }
    }
    if has_reference {
        if let Some(i) = block_idx {
            info.blocks[i].keyframe = false;
        }
    }
    Ok(())
}

/// Reads a block header and returns
/// `(track, relative timestamp, keyframe, data offset, data length)`.
fn parse_mkv_block_header<R: Read + Seek>(
    r: &mut EbmlReader<R>,
    end: u64,
    simple: bool,
) -> Result<(u64, i16, bool, u64, u64), String> {
    let first = r.read_u8()?;
    let len = ebml_first_len(first).ok_or_else(|| "invalid block track number".to_owned())?;
    let mut track = (first as u64) & (0xFF_u64 >> len);
    for _ in 1..len {
        track = (track << 8) | r.read_u8()? as u64;
    }
    if track == 0 {
        return Err("invalid block track number".to_owned());
    }
    let ts_hi = r.read_u8()?;
    let ts_lo = r.read_u8()?;
    let rel_ts = i16::from_be_bytes([ts_hi, ts_lo]);
    let flags = r.read_u8()?;
    if flags & 0x06 != 0 {
        return Err("laced MKV blocks are not supported".to_owned());
    }
    let keyframe = if simple { flags & 0x80 != 0 } else { true };
    let data_off = r.pos;
    let data_len = end.saturating_sub(data_off);
    Ok((track, rel_ts, keyframe, data_off, data_len))
}

fn read_src_range(
    src_reader: &mut BufReader<File>,
    src_pos: &mut u64,
    offset: u64,
    size: u64,
) -> Result<Vec<u8>, String> {
    const MAX_BLOCK: u64 = 256 * 1024 * 1024;
    if size > MAX_BLOCK {
        return Err("MKV block is implausibly large".to_owned());
    }
    if *src_pos != offset {
        src_reader
            .seek(SeekFrom::Start(offset))
            .map_err(|e| format!("seek source mkv: {e}"))?;
        *src_pos = offset;
    }
    let mut buf = vec![0_u8; size as usize];
    src_reader
        .read_exact(&mut buf)
        .map_err(|e| format!("read source mkv: {e}"))?;
    *src_pos += size;
    Ok(buf)
}

/// Rebuilds an MP4 from an MKV clip recorded by Rewind so the lossless trim and
/// editor paths (which are MP4 based) can process it.
pub fn remux_mkv_to_mp4(
    src_path: &Path,
    dst_path: &Path,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Mp4Metadata, String> {
    if dst_path.exists() {
        return Err(format!("Output file already exists: {}", dst_path.display()));
    }
    let info = parse_mkv_file(src_path)?;
    let vtrack = info
        .tracks
        .iter()
        .find(|t| t.track_type == 1)
        .ok_or_else(|| "MKV has no video track".to_owned())?;
    let codec = match vtrack.codec_id.as_str() {
        "V_MPEGH/ISO/HEVC" => VideoCodec::Hevc,
        "V_AV1" => VideoCodec::Av1,
        "V_MPEG4/ISO/AVC" => VideoCodec::H264,
        other => return Err(format!("Unsupported MKV video codec: {other}")),
    };
    if !vtrack.codec_private.is_empty() {
        return Err("Only MKV files recorded by Rewind can be remuxed".to_owned());
    }
    if vtrack.width == 0 || vtrack.height == 0 {
        return Err("MKV video track is missing its dimensions".to_owned());
    }
    let (width, height) = (vtrack.width, vtrack.height);

    let mut vblocks: Vec<&MkvBlockRef> = info
        .blocks
        .iter()
        .filter(|b| b.track == vtrack.number)
        .collect();
    vblocks.sort_by_key(|b| b.timestamp_ticks);
    if vblocks.is_empty() {
        return Err("MKV has no video frames".to_owned());
    }

    if let Some(avail) = crate::library::free_disk_space_bytes(
        dst_path.parent().unwrap_or_else(|| Path::new(".")),
    ) {
        const RESERVE: u64 = 500 * 1024 * 1024;
        let src_len = fs::metadata(src_path).map(|m| m.len()).unwrap_or(0);
        let needed = src_len.saturating_add(RESERVE);
        if avail < needed {
            return Err(format!(
                "Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)",
                avail / (1024 * 1024),
                needed / (1024 * 1024)
            ));
        }
    }

    let mut src = BufReader::with_capacity(
        256 * 1024,
        File::open(src_path).map_err(|e| format!("open mkv: {e}"))?,
    );
    let mut src_pos = u64::MAX;
    let mut copy_buf = vec![0_u8; 256 * 1024];

    struct MkvRemuxGuard(Option<std::path::PathBuf>);
    impl Drop for MkvRemuxGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let tmp_dst = dst_path.with_extension("mp4.mkvtmp");
    let mut tmp_guard = MkvRemuxGuard(Some(tmp_dst.clone()));
    let mut f = BufWriter::new(
        File::create(&tmp_dst).map_err(|e| format!("create tmp mp4: {e}"))?,
    );

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| format!("write ftyp: {e}"))?;
    let mdat_pos = begin_mdat(&mut f)?;

    let ticks_to_100ns =
        |ticks: i64| -> i64 { ticks.saturating_mul(info.timestamp_scale_ns as i64) / 100 };
    let video_timescale = 90_000_u32;
    let mut vparams = VideoCodecParams::default();
    let mut vid_samples: Vec<MuxedSample> = Vec::with_capacity(vblocks.len());
    let mut vid_total_ticks = 0_u64;
    let default_dur_100ns = (vtrack.default_duration_ns / 100) as i64;
    for (i, b) in vblocks.iter().enumerate() {
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
            return Err("Cancelled".to_owned());
        }
        let pts = ticks_to_100ns(b.timestamp_ticks);
        let dur_100ns = if let Some(next) = vblocks.get(i + 1) {
            (ticks_to_100ns(next.timestamp_ticks) - pts).max(1)
        } else if default_dur_100ns > 0 {
            default_dur_100ns
        } else if i > 0 {
            (pts - ticks_to_100ns(vblocks[i - 1].timestamp_ticks)).max(1)
        } else {
            333_333
        };
        let ticks =
            (((dur_100ns as u128) * video_timescale as u128 + 5_000_000) / 10_000_000).max(1) as u32;
        let data = read_src_range(&mut src, &mut src_pos, b.offset, b.len)?;
        let Some((sample, is_sync)) = convert_video_sample(codec, &data, &mut vparams, b.keyframe)
        else {
            continue;
        };
        let offset = f.stream_position().map_err(|e| e.to_string())?;
        f.write_all(&sample).map_err(|e| e.to_string())?;
        vid_samples.push(MuxedSample {
            offset,
            size: sample.len() as u32,
            duration_ticks: ticks,
            cts_offset: 0,
            is_sync,
        });
        vid_total_ticks += ticks as u64;
    }
    if vid_samples.is_empty() {
        return Err("MKV video produced zero MP4 samples".to_owned());
    }

    struct MuxedAudioTrack {
        name: Vec<u8>,
        samples: Vec<MuxedSample>,
        total_ticks: u64,
        stsd: Vec<u8>,
        enabled: bool,
        alternate_group: u16,
    }
    let audio_tracks: Vec<&MkvTrackInfo> =
        info.tracks.iter().filter(|t| t.track_type == 2).collect();
    let mut audio_out: Vec<MuxedAudioTrack> = Vec::new();
    for atrk in &audio_tracks {
        let mut ab: Vec<&MkvBlockRef> = info
            .blocks
            .iter()
            .filter(|b| b.track == atrk.number)
            .collect();
        ab.sort_by_key(|b| b.timestamp_ticks);
        if ab.is_empty() {
            continue;
        }
        let stsd = match atrk.codec_id.as_str() {
            "A_AAC" => {
                if atrk.codec_private.is_empty() {
                    return Err("MKV AAC track is missing its codec config".to_owned());
                }
                build_aac_stsd(&atrk.codec_private)
            }
            "A_PCM/INT/LIT" => build_pcm_sowt_stsd(),
            other => return Err(format!("Unsupported MKV audio codec: {other}")),
        };
        let is_mix = atrk.number == 2;
        let name: Vec<u8> = match atrk.number {
            2 => MIX_TRACK_NAME.as_bytes().to_vec(),
            3 => b"Microphone".to_vec(),
            _ => b"Rewind Audio".to_vec(),
        };
        let mut samples = Vec::with_capacity(ab.len());
        let mut total_ticks = 0_u64;
        for b in ab {
            if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
                return Err("Cancelled".to_owned());
            }
            if b.len < 4 {
                continue;
            }
            let dur = match atrk.codec_id.as_str() {
                "A_AAC" => 1024_u32,
                _ => (b.len / 4) as u32,
            };
            if dur == 0 {
                continue;
            }
            let size = b.len.min(u32::MAX as u64) as u32;
            let offset = copy_src_sample(
                &mut src,
                &mut src_pos,
                b.offset,
                size,
                &mut f,
                &mut copy_buf,
            )?;
            samples.push(MuxedSample {
                offset,
                size,
                duration_ticks: dur,
                cts_offset: 0,
                is_sync: true,
            });
            total_ticks += dur as u64;
        }
        if samples.is_empty() {
            continue;
        }
        let enabled = audio_tracks.len() == 1 || is_mix;
        let alternate_group = if is_mix || audio_tracks.len() == 1 { 0 } else { 1 };
        audio_out.push(MuxedAudioTrack {
            name,
            samples,
            total_ticks,
            stsd,
            enabled,
            alternate_group,
        });
    }

    finish_mdat(&mut f, mdat_pos)?;

    let movie_timescale = 1000_u32;
    let movie_dur_ms =
        ((vid_total_ticks * movie_timescale as u64) / video_timescale as u64).max(1) as u32;
    let mut moov_body = Vec::new();
    let next_track_id = 2 + audio_out.len() as u32;
    moov_body.extend_from_slice(&build_mvhd(movie_timescale, movie_dur_ms, next_track_id));
    let v_stsd = build_video_stsd(codec, width, height, &vparams.vps, &vparams.sps, &vparams.pps);
    moov_body.extend_from_slice(&build_video_trak(
        1,
        movie_dur_ms,
        video_timescale,
        vid_total_ticks as u32,
        width,
        height,
        &v_stsd,
        &vid_samples,
    ));
    let audio_timescale = 48_000_u32;
    for (idx, tr) in audio_out.iter().enumerate() {
        let dur_ms = ((tr.total_ticks * movie_timescale as u64) / audio_timescale as u64).max(1) as u32;
        moov_body.extend_from_slice(&build_audio_trak(
            (idx + 2) as u32,
            dur_ms,
            audio_timescale,
            tr.total_ticks as u32,
            &tr.stsd,
            &tr.samples,
            &tr.name,
            tr.enabled,
            tr.alternate_group,
        ));
    }
    write_box(&mut f, *b"moov", &moov_body).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    probe_mp4_metadata(&tmp_dst).map_err(|e| format!("verify remuxed mp4: {e}"))?;
    fs::rename(&tmp_dst, dst_path).map_err(|e| format!("rename remuxed mp4: {e}"))?;
    tmp_guard.0 = None;
    probe_mp4_metadata(dst_path)
}

fn split_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    if starts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let (pos, sc_len) = starts[idx];
        let payload_start = pos + sc_len;
        let payload_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if payload_start < payload_end {
            out.push(&data[payload_start..payload_end]);
        }
    }
    out
}

fn write_box<W: Write>(w: &mut W, tag: [u8; 4], payload: &[u8]) -> std::io::Result<()> {
    let sz = (8 + payload.len()) as u32;
    w.write_all(&sz.to_be_bytes())?;
    w.write_all(&tag)?;
    w.write_all(payload)
}

fn box_bytes(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(&tag);
    out.extend_from_slice(payload);
    out
}

fn build_mvhd(timescale: u32, duration: u32, next_track_id: u32) -> Vec<u8> {
    let mut b = vec![0_u8; 100];
    b[12..16].copy_from_slice(&timescale.to_be_bytes());
    b[16..20].copy_from_slice(&duration.to_be_bytes());
    b[20..24].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[24..26].copy_from_slice(&0x0100_u16.to_be_bytes());
    b[36..40].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[52..56].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[68..72].copy_from_slice(&0x4000_0000_u32.to_be_bytes());
    b[96..100].copy_from_slice(&next_track_id.to_be_bytes());
    box_bytes(*b"mvhd", &b)
}

fn build_tkhd(
    track_id: u32,
    duration: u32,
    width: u32,
    height: u32,
    is_audio: bool,
    enabled: bool,
    alternate_group: u16,
) -> Vec<u8> {
    let mut b = vec![0_u8; 84];
    b[3] = if enabled { 0x03 } else { 0x02 };
    b[12..16].copy_from_slice(&track_id.to_be_bytes());
    b[20..24].copy_from_slice(&duration.to_be_bytes());
    if is_audio {
        b[34..36].copy_from_slice(&alternate_group.to_be_bytes());
        b[36..38].copy_from_slice(&0x0100_u16.to_be_bytes());
    }
    b[40..44].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[56..60].copy_from_slice(&0x0001_0000_u32.to_be_bytes());
    b[72..76].copy_from_slice(&0x4000_0000_u32.to_be_bytes());
    b[76..80].copy_from_slice(&(width << 16).to_be_bytes());
    b[80..84].copy_from_slice(&(height << 16).to_be_bytes());
    box_bytes(*b"tkhd", &b)
}

fn build_mdhd(timescale: u32, duration: u32) -> Vec<u8> {
    let mut b = vec![0_u8; 24];
    b[12..16].copy_from_slice(&timescale.to_be_bytes());
    b[16..20].copy_from_slice(&duration.to_be_bytes());
    b[20..22].copy_from_slice(&0x55C4_u16.to_be_bytes());
    box_bytes(*b"mdhd", &b)
}

fn build_hdlr(handler_type: [u8; 4], name: &[u8]) -> Vec<u8> {
    let mut b = vec![0_u8; 24];
    b[8..12].copy_from_slice(&handler_type);
    b.extend_from_slice(name);
    b.push(0);
    box_bytes(*b"hdlr", &b)
}

fn build_dinf() -> Vec<u8> {
    let url = box_bytes(*b"url ", &[0, 0, 0, 1]);
    let mut dref = vec![0, 0, 0, 0, 0, 0, 0, 1];
    dref.extend_from_slice(&url);
    box_bytes(*b"dinf", &box_bytes(*b"dref", &dref))
}

fn build_video_stsd(
    codec: VideoCodec,
    width: u32,
    height: u32,
    vps: &[Vec<u8>],
    sps: &[Vec<u8>],
    pps: &[Vec<u8>],
) -> Vec<u8> {
    let (sample_tag, cfg_box) = match codec {
        VideoCodec::H264 => (*b"avc1", build_avcc_box(sps, pps)),
        VideoCodec::Hevc => (*b"hvc1", build_hvcc_box(vps, sps, pps)),
        VideoCodec::Av1 => (*b"av01", box_bytes(*b"av1C", &[0x81, 0x04, 0x0C, 0x00])),
    };

    let mut entry = vec![0_u8; 78];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&(width as u16).to_be_bytes());
    entry[26..28].copy_from_slice(&(height as u16).to_be_bytes());
    entry[28..32].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[32..36].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[40..42].copy_from_slice(&1_u16.to_be_bytes());
    entry[74..76].copy_from_slice(&24_u16.to_be_bytes());
    entry[76..78].copy_from_slice(&(-1_i16).to_be_bytes());
    entry.extend_from_slice(&cfg_box);
    let mut pasp = Vec::with_capacity(8);
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    entry.extend_from_slice(&box_bytes(*b"pasp", &pasp));

    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(sample_tag, &entry));
    box_bytes(*b"stsd", &stsd)
}

fn build_avcc_box(sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let default_sps = vec![0x67, 0x64, 0x00, 0x2A, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58];
    let default_pps = vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
    let sps_ref = if sps.is_empty() { &default_sps } else { &sps[0] };
    let pps_ref = if pps.is_empty() { &default_pps } else { &pps[0] };

    let mut b = vec![
        1,
        *sps_ref.get(1).unwrap_or(&0x64),
        *sps_ref.get(2).unwrap_or(&0x00),
        *sps_ref.get(3).unwrap_or(&0x2A),
        0xFF,
        0xE1,
    ];
    b.extend_from_slice(&(sps_ref.len() as u16).to_be_bytes());
    b.extend_from_slice(sps_ref);
    b.push(1);
    b.extend_from_slice(&(pps_ref.len() as u16).to_be_bytes());
    b.extend_from_slice(pps_ref);
    box_bytes(*b"avcC", &b)
}

fn build_hvcc_box(vps: &[Vec<u8>], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0_u8; 23];
    b[0] = 1;
    b[1] = 0x01;
    b[2] = 0x60;
    b[12] = 0x99;
    b[13] = 0xF0;
    b[14] = 0x00;
    b[15] = 0xFC;
    b[16] = 0xFD;
    b[17] = 0xF8;
    b[18] = 0xF8;
    b[21] = 0xFF;
    let mut arrays: Vec<(u8, &[u8])> = Vec::new();
    if let Some(v) = vps.first() {
        arrays.push((32, v.as_slice()));
    }
    if let Some(s) = sps.first() {
        arrays.push((33, s.as_slice()));
    }
    if let Some(p) = pps.first() {
        arrays.push((34, p.as_slice()));
    }
    b[22] = arrays.len() as u8;
    for (nal_type, nal) in arrays {
        b.push(0x80 | (nal_type & 0x3F));
        b.extend_from_slice(&1_u16.to_be_bytes());
        b.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        b.extend_from_slice(nal);
    }
    box_bytes(*b"hvcC", &b)
}

fn build_pcm_sowt_stsd() -> Vec<u8> {
    let mut entry = vec![0_u8; 28];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[16..18].copy_from_slice(&2_u16.to_be_bytes());
    entry[18..20].copy_from_slice(&16_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&48_000_u16.to_be_bytes());
    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(*b"sowt", &entry));
    box_bytes(*b"stsd", &stsd)
}

fn build_aac_stsd(asc: &[u8]) -> Vec<u8> {
    let raw_asc = if asc.is_empty() { &[0x11, 0x90] } else { asc };
    let asc_slice = &raw_asc[..raw_asc.len().min(200)];
    let mut dec_spec = vec![0x05_u8, asc_slice.len() as u8];
    dec_spec.extend_from_slice(asc_slice);

    let mut dec_cfg_body = Vec::new();
    dec_cfg_body.push(0x40);
    dec_cfg_body.push(0x15);
    dec_cfg_body.extend_from_slice(&[0x00, 0x00, 0x00]);
    dec_cfg_body.extend_from_slice(&192_000_u32.to_be_bytes());
    dec_cfg_body.extend_from_slice(&192_000_u32.to_be_bytes());
    dec_cfg_body.extend_from_slice(&dec_spec);
    let mut dec_cfg = vec![0x04_u8, dec_cfg_body.len() as u8];
    dec_cfg.extend_from_slice(&dec_cfg_body);

    let sl_cfg = [0x06_u8, 0x01, 0x02];

    let mut es_body = Vec::new();
    es_body.extend_from_slice(&[0x00, 0x01, 0x00]);
    es_body.extend_from_slice(&dec_cfg);
    es_body.extend_from_slice(&sl_cfg);

    let mut esds = vec![0_u8, 0, 0, 0, 0x03, es_body.len() as u8];
    esds.extend_from_slice(&es_body);
    let esds_box = box_bytes(*b"esds", &esds);

    let mut entry = vec![0_u8; 28];
    entry[6..8].copy_from_slice(&1_u16.to_be_bytes());
    entry[16..18].copy_from_slice(&2_u16.to_be_bytes());
    entry[18..20].copy_from_slice(&16_u16.to_be_bytes());
    entry[24..26].copy_from_slice(&48_000_u16.to_be_bytes());
    entry.extend_from_slice(&esds_box);

    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend_from_slice(&box_bytes(*b"mp4a", &entry));
    box_bytes(*b"stsd", &stsd)
}

fn ensure_video_stsd_pasp(stsd_box: &[u8]) -> Vec<u8> {
    if stsd_box.len() < 102 || &stsd_box[4..8] != b"stsd" || be_u32(stsd_box, 12) != 1 {
        return stsd_box.to_vec();
    }
    let entry_size = be_u32(stsd_box, 16) as usize;
    if entry_size < 86 || 16 + entry_size > stsd_box.len() {
        return stsd_box.to_vec();
    }
    let children = &stsd_box[102..16 + entry_size];
    for (tag, _) in iter_boxes(children) {
        if &tag == b"pasp" {
            return stsd_box.to_vec();
        }
    }
    let mut pasp = Vec::with_capacity(8);
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    pasp.extend_from_slice(&1_u32.to_be_bytes());
    let pasp_box = box_bytes(*b"pasp", &pasp);

    let mut out = Vec::with_capacity(stsd_box.len() + pasp_box.len());
    out.extend_from_slice(&stsd_box[..16 + entry_size]);
    out.extend_from_slice(&pasp_box);
    out.extend_from_slice(&stsd_box[16 + entry_size..]);
    let new_stsd_size = (be_u32(&out, 0) + pasp_box.len() as u32).to_be_bytes();
    let new_entry_size = (entry_size as u32 + pasp_box.len() as u32).to_be_bytes();
    out[0..4].copy_from_slice(&new_stsd_size);
    out[16..20].copy_from_slice(&new_entry_size);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_video_trak(
    track_id: u32,
    movie_dur: u32,
    timescale: u32,
    media_dur: u32,
    width: u32,
    height: u32,
    stsd: &[u8],
    samples: &[MuxedSample],
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, movie_dur, width, height, false, true, 0);
    let mdhd = build_mdhd(timescale, media_dur);
    let hdlr = build_hdlr(*b"vide", b"Rewind Video");
    let vmhd = box_bytes(*b"vmhd", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    let dinf = build_dinf();
    let stbl = build_stbl(stsd, samples, true);
    let mut minf = Vec::new();
    minf.extend_from_slice(&vmhd);
    minf.extend_from_slice(&dinf);
    minf.extend_from_slice(&stbl);
    let mut mdia = Vec::new();
    mdia.extend_from_slice(&mdhd);
    mdia.extend_from_slice(&hdlr);
    mdia.extend_from_slice(&box_bytes(*b"minf", &minf));
    let mut trak = Vec::new();
    trak.extend_from_slice(&tkhd);
    trak.extend_from_slice(&box_bytes(*b"mdia", &mdia));
    box_bytes(*b"trak", &trak)
}

#[allow(clippy::too_many_arguments)]
fn build_audio_trak(
    track_id: u32,
    movie_dur: u32,
    timescale: u32,
    media_dur: u32,
    stsd: &[u8],
    samples: &[MuxedSample],
    handler_name: &[u8],
    enabled: bool,
    alternate_group: u16,
) -> Vec<u8> {
    let tkhd = build_tkhd(track_id, movie_dur, 0, 0, true, enabled, alternate_group);
    let mdhd = build_mdhd(timescale, media_dur);
    let hdlr = build_hdlr(*b"soun", handler_name);
    let smhd = box_bytes(*b"smhd", &[0, 0, 0, 0, 0, 0, 0, 0]);
    let dinf = build_dinf();
    let stbl = build_stbl(stsd, samples, false);
    let mut minf = Vec::new();
    minf.extend_from_slice(&smhd);
    minf.extend_from_slice(&dinf);
    minf.extend_from_slice(&stbl);
    let mut mdia = Vec::new();
    mdia.extend_from_slice(&mdhd);
    mdia.extend_from_slice(&hdlr);
    mdia.extend_from_slice(&box_bytes(*b"minf", &minf));
    let mut trak = Vec::new();
    trak.extend_from_slice(&tkhd);
    trak.extend_from_slice(&box_bytes(*b"mdia", &mdia));
    box_bytes(*b"trak", &trak)
}

fn build_stbl(stsd: &[u8], samples: &[MuxedSample], emit_stss: bool) -> Vec<u8> {
    let mut stts_runs: Vec<(u32, u32)> = Vec::new();
    for s in samples {
        if let Some(last) = stts_runs.last_mut() {
            if last.1 == s.duration_ticks {
                last.0 += 1;
                continue;
            }
        }
        stts_runs.push((1, s.duration_ticks));
    }
    let mut stts = vec![0, 0, 0, 0];
    stts.extend_from_slice(&(stts_runs.len() as u32).to_be_bytes());
    for (cnt, dur) in stts_runs {
        stts.extend_from_slice(&cnt.to_be_bytes());
        stts.extend_from_slice(&dur.to_be_bytes());
    }

    let mut stsc = vec![0, 0, 0, 0];
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());

    let mut stsz = vec![0, 0, 0, 0, 0, 0, 0, 0];
    stsz.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    for s in samples {
        stsz.extend_from_slice(&s.size.to_be_bytes());
    }

    let use_co64 = samples.iter().any(|s| s.offset > u32::MAX as u64);
    let chunk_box = if use_co64 {
        let mut co64 = vec![0, 0, 0, 0];
        co64.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            co64.extend_from_slice(&s.offset.to_be_bytes());
        }
        box_bytes(*b"co64", &co64)
    } else {
        let mut stco = vec![0, 0, 0, 0];
        stco.extend_from_slice(&(samples.len() as u32).to_be_bytes());
        for s in samples {
            stco.extend_from_slice(&(s.offset as u32).to_be_bytes());
        }
        box_bytes(*b"stco", &stco)
    };

    let mut body = Vec::new();
    body.extend_from_slice(stsd);
    body.extend_from_slice(&box_bytes(*b"stts", &stts));
    if samples.iter().any(|s| s.cts_offset != 0) {
        let mut ctts_runs: Vec<(u32, i32)> = Vec::new();
        for s in samples {
            if let Some(last) = ctts_runs.last_mut() {
                if last.1 == s.cts_offset {
                    last.0 += 1;
                    continue;
                }
            }
            ctts_runs.push((1, s.cts_offset));
        }
        let version = u8::from(samples.iter().any(|s| s.cts_offset < 0));
        let mut ctts = vec![version, 0, 0, 0];
        ctts.extend_from_slice(&(ctts_runs.len() as u32).to_be_bytes());
        for (cnt, off) in ctts_runs {
            ctts.extend_from_slice(&cnt.to_be_bytes());
            if version == 1 {
                ctts.extend_from_slice(&off.to_be_bytes());
            } else {
                ctts.extend_from_slice(&(off as u32).to_be_bytes());
            }
        }
        body.extend_from_slice(&box_bytes(*b"ctts", &ctts));
    }
    if emit_stss {
        let syncs: Vec<u32> = samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| if s.is_sync { Some((i + 1) as u32) } else { None })
            .collect();
        if !syncs.is_empty() {
            let mut stss = vec![0, 0, 0, 0];
            stss.extend_from_slice(&(syncs.len() as u32).to_be_bytes());
            for idx in syncs {
                stss.extend_from_slice(&idx.to_be_bytes());
            }
            body.extend_from_slice(&box_bytes(*b"stss", &stss));
        }
    }
    body.extend_from_slice(&box_bytes(*b"stsc", &stsc));
    body.extend_from_slice(&box_bytes(*b"stsz", &stsz));
    body.extend_from_slice(&chunk_box);
    box_bytes(*b"stbl", &body)
}

struct ParsedTrack {
    is_video: bool,
    width: u32,
    height: u32,
    timescale: u32,
    mdhd_duration: u64,
    stsd_box: Vec<u8>,
    codec_label: String,
    handler_name: String,
    samples: Vec<MuxedSample>,
}

fn begin_mdat(f: &mut BufWriter<File>) -> Result<u64, String> {
    let mdat_pos = f.stream_position().map_err(|e| e.to_string())?;
    f.write_all(&8_u32.to_be_bytes()).map_err(|e| e.to_string())?;
    f.write_all(b"free").map_err(|e| e.to_string())?;
    f.write_all(&0_u32.to_be_bytes()).map_err(|e| e.to_string())?;
    f.write_all(b"mdat").map_err(|e| e.to_string())?;
    Ok(mdat_pos)
}

fn finish_mdat(f: &mut BufWriter<File>, mdat_pos: u64) -> Result<(), String> {
    let mdat_end = f.stream_position().map_err(|e| e.to_string())?;
    let mdat_32_size = mdat_end - (mdat_pos + 8);
    f.flush().map_err(|e| e.to_string())?;
    let inner = f.get_mut();
    if let Ok(sz32) = u32::try_from(mdat_32_size) {
        inner
            .seek(SeekFrom::Start(mdat_pos + 8))
            .map_err(|e| e.to_string())?;
        inner
            .write_all(&sz32.to_be_bytes())
            .map_err(|e| e.to_string())?;
    } else {
        let total_64 = mdat_end - mdat_pos;
        inner
            .seek(SeekFrom::Start(mdat_pos))
            .map_err(|e| e.to_string())?;
        inner
            .write_all(&1_u32.to_be_bytes())
            .map_err(|e| e.to_string())?;
        inner.write_all(b"mdat").map_err(|e| e.to_string())?;
        inner
            .write_all(&total_64.to_be_bytes())
            .map_err(|e| e.to_string())?;
    }
    inner
        .seek(SeekFrom::Start(mdat_end))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn read_and_parse_mp4_moov(path: &Path) -> Result<(u32, u32, Vec<ParsedTrack>), String> {
    let mut file = File::open(path).map_err(|e| format!("open mp4: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("stat mp4: {e}"))?
        .len();
    let moov = read_moov_bytes(&mut file, file_len)?;
    parse_moov_bytes(&moov)
}

pub fn probe_mp4_audio_track_names(path: &Path) -> Vec<String> {
    let Ok((_, _, tracks)) = read_and_parse_mp4_moov(path) else {
        return Vec::new();
    };
    tracks
        .into_iter()
        .filter(|t| !t.is_video)
        .map(|t| t.handler_name)
        .collect()
}

fn be_u16(b: &[u8], off: usize) -> u16 {
    b.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_be_bytes)
        .unwrap_or(0)
}

fn be_u32(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_be_bytes)
        .unwrap_or(0)
}

fn be_u64(b: &[u8], off: usize) -> u64 {
    b.get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_be_bytes)
        .unwrap_or(0)
}

fn iter_boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut off = 0;
    while off + 8 <= data.len() {
        let sz = be_u32(data, off) as usize;
        let Some(tag) = data
            .get(off + 4..off + 8)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
        else {
            break;
        };
        let (hdr, total) = if sz == 1 && off + 16 <= data.len() {
            let big = be_u64(data, off + 8) as usize;
            (16, big)
        } else if sz == 0 {
            (8, data.len() - off)
        } else {
            (8, sz)
        };
        let Some(end) = off.checked_add(total) else {
            break;
        };
        if total < hdr || end > data.len() {
            break;
        }
        out.push((tag, &data[off + hdr..end]));
        off = end;
    }
    out
}

fn read_moov_bytes(file: &mut File, file_len: u64) -> Result<Vec<u8>, String> {
    let mut pos = 0_u64;
    let mut hdr = [0_u8; 8];
    while pos + 8 <= file_len {
        file.seek(SeekFrom::Start(pos)).map_err(|e| format!("seek mp4 box: {e}"))?;
        file.read_exact(&mut hdr).map_err(|e| format!("read mp4 box header: {e}"))?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let tag = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (hdr_len, box_len) = if size32 == 1 {
            if pos + 16 > file_len {
                break;
            }
            let mut ext = [0_u8; 8];
            file.read_exact(&mut ext).map_err(|e| format!("read mp4 largesize: {e}"))?;
            (16_u64, u64::from_be_bytes(ext))
        } else if size32 == 0 {
            (8_u64, file_len - pos)
        } else {
            (8_u64, size32)
        };
        let Some(end_pos) = pos.checked_add(box_len) else {
            break;
        };
        if box_len < hdr_len || end_pos > file_len {
            break;
        }
        if &tag == b"moov" {
            let body_u64 = box_len - hdr_len;
            if body_u64 > 64 * 1024 * 1024 {
                return Err("moov atom exceeds 64 MB limit".to_owned());
            }
            let body_len = usize::try_from(body_u64)
                .map_err(|_| "moov atom exceeds addressable memory".to_owned())?;
            let mut moov = vec![0_u8; body_len];
            file.read_exact(&mut moov).map_err(|e| format!("read moov atom: {e}"))?;
            return Ok(moov);
        }
        pos = end_pos;
    }
    Err("Missing moov atom".to_owned())
}

fn parse_moov_bytes(moov: &[u8]) -> Result<(u32, u32, Vec<ParsedTrack>), String> {
    let mut movie_timescale = 1000_u32;
    let mut movie_duration = 0_u32;
    let mut tracks = Vec::new();

    for (tag, body) in iter_boxes(moov) {
        if &tag == b"mvhd" && body.len() >= 20 {
            let v = body[0];
            if v == 0 {
                movie_timescale = be_u32(body, 12).max(1);
                movie_duration = (be_u32(body, 16) as u64).min(u32::MAX as u64) as u32;
            } else if v == 1 && body.len() >= 32 {
                movie_timescale = be_u32(body, 20).max(1);
                movie_duration = be_u64(body, 24).min(u32::MAX as u64) as u32;
            }
        } else if &tag == b"trak" {
            if let Some(t) = parse_single_trak(body) {
                tracks.push(t);
            }
        }
    }

    if tracks.is_empty() {
        return Err("No valid tracks in MP4".to_owned());
    }
    Ok((movie_timescale, movie_duration, tracks))
}

fn copy_src_sample(
    src_reader: &mut BufReader<File>,
    src_pos: &mut u64,
    offset: u64,
    size: u32,
    dst: &mut BufWriter<File>,
    scratch: &mut [u8],
) -> Result<u64, String> {
    let new_off = dst.stream_position().map_err(|e| e.to_string())?;
    if *src_pos != offset {
        src_reader
            .seek(SeekFrom::Start(offset))
            .map_err(|e| format!("seek source mp4: {e}"))?;
        *src_pos = offset;
    }
    let mut remaining = size as usize;
    while remaining > 0 {
        let to_read = remaining.min(scratch.len());
        src_reader
            .read_exact(&mut scratch[..to_read])
            .map_err(|e| format!("read source mp4: {e}"))?;
        dst.write_all(&scratch[..to_read])
            .map_err(|e| e.to_string())?;
        *src_pos += to_read as u64;
        remaining -= to_read;
    }
    Ok(new_off)
}

fn parse_single_trak(trak_body: &[u8]) -> Option<ParsedTrack> {
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut timescale = 90_000_u32;
    let mut mdhd_duration = 0_u64;
    let mut is_video = false;
    let mut stsd_box = Vec::new();
    let mut codec_label = String::new();
    let mut handler_name = String::new();
    let mut stts_entries: Vec<(u32, u32)> = Vec::new();
    let mut ctts_entries: Vec<(u32, i32)> = Vec::new();
    let mut stsc_entries: Vec<(u32, u32, u32)> = Vec::new();
    let mut stsz_sizes: Vec<u32> = Vec::new();
    let mut chunk_offsets: Vec<u64> = Vec::new();
    let mut sync_set: Vec<u32> = Vec::new();

    for (tag, body) in iter_boxes(trak_body) {
        if &tag == b"tkhd" && body.len() >= 84 {
            width = be_u32(body, 76) >> 16;
            height = be_u32(body, 80) >> 16;
        } else if &tag == b"mdia" {
            for (mtag, mbody) in iter_boxes(body) {
                if &mtag == b"mdhd" && mbody.len() >= 20 {
                    let v = mbody[0];
                    if v == 0 {
                        timescale = be_u32(mbody, 12).max(1);
                        mdhd_duration = be_u32(mbody, 16) as u64;
                    } else if v == 1 && mbody.len() >= 32 {
                        timescale = be_u32(mbody, 20).max(1);
                        mdhd_duration = be_u64(mbody, 24);
                    }
                } else if &mtag == b"hdlr" && mbody.len() >= 12 {
                    is_video = &mbody[8..12] == b"vide";
                    if mbody.len() > 24 {
                        let raw = &mbody[24..];
                        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        handler_name = String::from_utf8_lossy(&raw[..end]).trim().to_owned();
                    }
                } else if &mtag == b"minf" {
                    for (nt, nb) in iter_boxes(mbody) {
                        if &nt == b"stbl" {
                            for (st, sb) in iter_boxes(nb) {
                                match &st {
                                    b"stsd" => {
                                        stsd_box = box_bytes(*b"stsd", sb);
                                        if sb.len() >= 16 {
                                            let fourcc = &sb[12..16];
                                            codec_label = match fourcc {
                                                b"hvc1" | b"hev1" => "HEVC".to_owned(),
                                                b"avc1" | b"avc3" => "H.264".to_owned(),
                                                b"av01" => "AV1".to_owned(),
                                                _ => String::from_utf8_lossy(fourcc).into_owned(),
                                            };
                                            if is_video && (width == 0 || height == 0) && sb.len() >= 44 {
                                                width = be_u16(sb, 40) as u32;
                                                height = be_u16(sb, 42) as u32;
                                            }
                                        }
                                    }
                                    b"stts" if sb.len() >= 8 => {
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 8);
                                        for i in 0..cnt {
                                            let p = 8 + i * 8;
                                            if p + 8 <= sb.len() {
                                                stts_entries.push((be_u32(sb, p), be_u32(sb, p + 4)));
                                            }
                                        }
                                    }
                                    b"ctts" if sb.len() >= 8 => {
                                        let ver = sb[0];
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 8);
                                        for i in 0..cnt {
                                            let p = 8 + i * 8;
                                            if p + 8 <= sb.len() {
                                                let off = if ver == 1 {
                                                    i32::from_be_bytes([
                                                        sb[p + 4],
                                                        sb[p + 5],
                                                        sb[p + 6],
                                                        sb[p + 7],
                                                    ])
                                                } else {
                                                    be_u32(sb, p + 4) as i32
                                                };
                                                ctts_entries.push((be_u32(sb, p), off));
                                            }
                                        }
                                    }
                                    b"stsc" if sb.len() >= 8 => {
                                        let cnt = (be_u32(sb, 4) as usize).min((sb.len() - 8) / 12);
                                        for i in 0..cnt {
                                            let p = 8 + i * 12;
                                            if p + 12 <= sb.len() {
                                                stsc_entries.push((
                                                    be_u32(sb, p),
                                                    be_u32(sb, p + 4),
                                                    be_u32(sb, p + 8),
                                                ));
                                            }
                                        }
                                    }
                                    b"stsz" if sb.len() >= 12 => {
                                        let const_sz = be_u32(sb, 4);
                                        let cnt = be_u32(sb, 8) as usize;
                                        if const_sz > 0 {
                                            if cnt > 2_000_000 {
                                                return None;
                                            }
                                            stsz_sizes = vec![const_sz; cnt];
                                        } else {
                                            let max_cnt = (sb.len().saturating_sub(12)) / 4;
                                            for i in 0..cnt.min(max_cnt) {
                                                let p = 12 + i * 4;
                                                stsz_sizes.push(be_u32(sb, p));
                                            }
                                        }
                                    }
                                    b"stco" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 4;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 4;
                                            chunk_offsets.push(be_u32(sb, p) as u64);
                                        }
                                    }
                                    b"co64" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 8;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 8;
                                            chunk_offsets.push(be_u64(sb, p));
                                        }
                                    }
                                    b"stss" if sb.len() >= 8 => {
                                        let cnt = be_u32(sb, 4) as usize;
                                        let max_cnt = (sb.len() - 8) / 4;
                                        for i in 0..cnt.min(max_cnt) {
                                            let p = 8 + i * 4;
                                            sync_set.push(be_u32(sb, p));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if stsz_sizes.is_empty() || chunk_offsets.is_empty() {
        return None;
    }

    let mut durs = Vec::with_capacity(stsz_sizes.len());
    for (cnt, dur) in stts_entries {
        for _ in 0..cnt {
            if durs.len() >= stsz_sizes.len() {
                break;
            }
            durs.push(dur.max(1));
        }
    }
    while durs.len() < stsz_sizes.len() {
        durs.push(1);
    }

    let mut cts_offsets = Vec::with_capacity(stsz_sizes.len());
    for (cnt, off) in ctts_entries {
        for _ in 0..cnt {
            if cts_offsets.len() >= stsz_sizes.len() {
                break;
            }
            cts_offsets.push(off);
        }
    }
    while cts_offsets.len() < stsz_sizes.len() {
        cts_offsets.push(0);
    }

    let mut samples = Vec::with_capacity(stsz_sizes.len());
    let mut sample_idx = 0_usize;
    let total_chunks = chunk_offsets.len();
    for (c_idx, chunk_offset) in chunk_offsets.iter().enumerate().take(total_chunks) {
        let chunk_num = (c_idx + 1) as u32;
        let samples_in_chunk = stsc_entries
            .iter()
            .rev()
            .find(|(first_chunk, _, _)| *first_chunk <= chunk_num)
            .map(|(_, spc, _)| *spc)
            .unwrap_or(1);

        let mut off = *chunk_offset;
        for _ in 0..samples_in_chunk {
            if sample_idx >= stsz_sizes.len() {
                break;
            }
            let sz = stsz_sizes[sample_idx];
            let dur = durs[sample_idx];
            let is_sync = sync_set.is_empty() || sync_set.binary_search(&((sample_idx + 1) as u32)).is_ok();
            samples.push(MuxedSample {
                offset: off,
                size: sz,
                duration_ticks: dur,
                cts_offset: cts_offsets[sample_idx],
                is_sync,
            });
            off = off.checked_add(sz as u64)?;
            sample_idx += 1;
        }
    }

    Some(ParsedTrack {
        is_video,
        width,
        height,
        timescale,
        mdhd_duration,
        stsd_box,
        codec_label,
        handler_name,
        samples,
    })
}

pub fn probe_mp4_metadata(path: &Path) -> Result<Mp4Metadata, String> {
    let (movie_ts, movie_dur, tracks) = read_and_parse_mp4_moov(path)?;
    let vid = tracks
        .iter()
        .find(|t| t.is_video)
        .ok_or_else(|| "No video track in MP4".to_owned())?;

    let sample_ticks: u64 = vid.samples.iter().map(|s| s.duration_ticks as u64).sum();
    let duration_secs = if vid.mdhd_duration > 0 {
        vid.mdhd_duration as f32 / vid.timescale as f32
    } else if sample_ticks > 0 {
        sample_ticks as f32 / vid.timescale as f32
    } else {
        movie_dur as f32 / movie_ts as f32
    };
    if vid.mdhd_duration > 0 && sample_ticks > 0 {
        let header_secs = vid.mdhd_duration as f64 / vid.timescale as f64;
        let sample_secs = sample_ticks as f64 / vid.timescale as f64;
        if header_secs > 0.0 && ((header_secs - sample_secs).abs() / header_secs) > 0.20 {
            crate::log::warn(
                "remuxer",
                &format!(
                    "duration mismatch for {} ({}): mdhd={:.2}s stts={:.2}s",
                    path.display(),
                    vid.codec_label,
                    header_secs,
                    sample_secs
                ),
            );
        }
    }
    let fps = if vid.mdhd_duration > 0 && !vid.samples.is_empty() && duration_secs > 0.05 {
        (vid.samples.len() as f32 / duration_secs)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else if vid.samples.len() >= 2 {
        let mut ticks: Vec<u32> = vid.samples[..vid.samples.len() - 1]
            .iter()
            .map(|s| s.duration_ticks.max(1))
            .collect();
        ticks.sort_unstable();
        let median_ticks = ticks[ticks.len() / 2].max(1);
        (vid.timescale as f32 / median_ticks as f32)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else if duration_secs > 0.05 {
        (vid.samples.len() as f32 / duration_secs)
            .round()
            .clamp(1.0, 1000.0) as u32
    } else {
        60
    };

    Ok(Mp4Metadata {
        duration_secs,
        width: vid.width,
        height: vid.height,
        fps,
        codec: vid.codec_label.clone(),
        track_count: tracks.len(),
    })
}

pub fn probe_mp4_keyframe_times(path: &Path) -> Vec<f32> {
    let Ok((_, _, tracks)) = read_and_parse_mp4_moov(path) else {
        return Vec::new();
    };
    let Some(vid) = tracks.iter().find(|t| t.is_video && t.timescale > 0) else {
        return Vec::new();
    };
    let ts = vid.timescale as f64;
    let mut dts_ticks: i64 = 0;
    let mut out = Vec::new();
    for s in &vid.samples {
        if s.is_sync {
            let pts_ticks = dts_ticks.saturating_add(s.cts_offset as i64).max(0);
            out.push((pts_ticks as f64 / ts) as f32);
        }
        dts_ticks = dts_ticks.saturating_add(s.duration_ticks as i64);
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

#[derive(Debug, Clone, Default)]
pub struct ClipEditSpec<'a> {
    pub start_secs: f32,
    pub end_secs: f32,
    pub vertical_9_16: bool,
    pub cut_ranges: &'a [(f32, f32)],
    pub muted_audio_tracks: &'a [usize],
    pub audio_mute_ranges: &'a [(usize, f32, f32)],
    pub track_volumes: &'a [(usize, f32)],
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

fn build_kept_intervals(start_secs: f32, end_secs: f32, cut_ranges: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let s0 = start_secs.max(0.0);
    let e0 = end_secs.max(s0 + 0.25);
    let mut cuts: Vec<(f32, f32)> = cut_ranges
        .iter()
        .filter_map(|&(a, b)| {
            let cs = a.min(b).clamp(s0, e0);
            let ce = a.max(b).clamp(s0, e0);
            if ce - cs > 0.05 {
                Some((cs, ce))
            } else {
                None
            }
        })
        .collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (cs, ce) in cuts {
        if let Some(last) = merged.last_mut() {
            if cs <= last.1 + 0.02 {
                last.1 = last.1.max(ce);
                continue;
            }
        }
        merged.push((cs, ce));
    }
    let mut kept = Vec::new();
    let mut cur = s0;
    for (cs, ce) in merged {
        if cs - cur > 0.05 {
            kept.push((cur, cs));
        }
        cur = cur.max(ce);
    }
    if e0 - cur > 0.05 {
        kept.push((cur, e0));
    }
    kept
}

fn encode_silent_aac_frame() -> Option<Vec<u8>> {
    let pcm = vec![0_u8; 1024 * 4 * 4];
    let (frames, _) = encode_pcm_to_aac(&pcm)?;
    frames.into_iter().last()
}

pub fn edit_mp4_lossless(
    src_path: &Path,
    dst_path: &Path,
    spec: &ClipEditSpec<'_>,
) -> Result<Mp4Metadata, String> {
    if src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("mkv"))
        .unwrap_or(false)
    {
        if dst_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("mkv"))
            .unwrap_or(false)
        {
            return Err("MKV clips must be saved as MP4".to_owned());
        }
        struct RemuxSrcGuard(Option<std::path::PathBuf>);
        impl Drop for RemuxSrcGuard {
            fn drop(&mut self) {
                if let Some(p) = self.0.take() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        if build_kept_intervals(spec.start_secs, spec.end_secs, spec.cut_ranges).is_empty() {
            return Err("Nothing left in clip after cuts".to_owned());
        }
        let tmp_mp4 = dst_path.with_extension("mkv-src.mp4");
        let _ = fs::remove_file(&tmp_mp4);
        let _guard = RemuxSrcGuard(Some(tmp_mp4.clone()));
        remux_mkv_to_mp4(src_path, &tmp_mp4, spec.cancel)?;
        return edit_mp4_lossless(&tmp_mp4, dst_path, spec);
    }
    let kept_intervals = build_kept_intervals(spec.start_secs, spec.end_secs, spec.cut_ranges);
    if kept_intervals.is_empty() {
        return Err("Nothing left in clip after cuts".to_owned());
    }

    let mut src_file = File::open(src_path).map_err(|e| format!("open source mp4: {e}"))?;
    let src_len = src_file
        .metadata()
        .map_err(|e| format!("stat source mp4: {e}"))?
        .len();
    let dst_check = dst_path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(avail) = crate::library::free_disk_space_bytes(dst_check) {
        const RESERVE: u64 = 500 * 1024 * 1024;
        let needed = src_len.saturating_add(RESERVE);
        if avail < needed {
            return Err(format!(
                "Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)",
                avail / (1024 * 1024),
                needed / (1024 * 1024)
            ));
        }
    }
    let moov_bytes = read_moov_bytes(&mut src_file, src_len)?;
    let (_, _, tracks) = parse_moov_bytes(&moov_bytes)?;
    drop(moov_bytes);
    let mut src_reader = BufReader::with_capacity(256 * 1024, src_file);
    let mut src_pos = u64::MAX;
    let mut copy_buf = vec![0_u8; 256 * 1024];
    let vid_idx = tracks
        .iter()
        .position(|t| t.is_video)
        .ok_or_else(|| "Source MP4 missing video track".to_owned())?;

    let vid = &tracks[vid_idx];
    let mut vid_segments: Vec<(usize, usize, f32, f32)> = Vec::new();
    let mut min_next_sample = 0_usize;

    for &(iv_start, iv_end) in &kept_intervals {
        let target_start_ticks = (iv_start.max(0.0) * vid.timescale as f32) as u64;
        let target_end_ticks = (iv_end.max(iv_start + 0.05) * vid.timescale as f32) as u64;

        let mut acc = 0_u64;
        let mut start_sample_idx = min_next_sample;
        let mut actual_start_ticks = 0_u64;
        let mut found_sync = false;
        let mut end_sample_idx = vid.samples.len();

        for (i, s) in vid.samples.iter().enumerate() {
            if i >= min_next_sample && s.is_sync && (acc <= target_start_ticks || (!found_sync && acc < target_end_ticks)) {
                start_sample_idx = i;
                actual_start_ticks = acc;
                found_sync = true;
            } else if i == min_next_sample && !found_sync {
                actual_start_ticks = acc;
            }
            acc += s.duration_ticks as u64;
            if acc >= target_end_ticks && i >= start_sample_idx {
                end_sample_idx = i + 1;
                break;
            }
        }
        if !found_sync {
            continue;
        }
        if start_sample_idx >= end_sample_idx {
            if min_next_sample < vid.samples.len() {
                end_sample_idx = (start_sample_idx + 1).min(vid.samples.len());
            } else {
                continue;
            }
        }
        min_next_sample = end_sample_idx;
        let actual_start_secs = actual_start_ticks as f32 / vid.timescale as f32;
        let vid_slice_ticks: u64 = vid.samples[start_sample_idx..end_sample_idx]
            .iter()
            .map(|s| s.duration_ticks as u64)
            .sum();
        let actual_end_secs = actual_start_secs + (vid_slice_ticks as f32 / vid.timescale as f32);
        vid_segments.push((start_sample_idx, end_sample_idx, actual_start_secs, actual_end_secs));
    }

    if vid_segments.is_empty() {
        return Err("No video frames in selected range".to_owned());
    }

    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    struct TrimTmpGuard(Option<std::path::PathBuf>);
    impl Drop for TrimTmpGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let tmp_dst = dst_path.with_extension("mp4.trimtmp");
    let mut tmp_guard = TrimTmpGuard(Some(tmp_dst.clone()));
    let mut f = BufWriter::new(File::create(&tmp_dst).map_err(|e| format!("create trimmed mp4: {e}"))?);

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"isom");
    ftyp.extend_from_slice(&512_u32.to_be_bytes());
    ftyp.extend_from_slice(b"isomiso2avc1mp41");
    write_box(&mut f, *b"ftyp", &ftyp).map_err(|e| e.to_string())?;

    let mdat_pos = begin_mdat(&mut f)?;

    let silent_aac: Option<Vec<u8>> = if !spec.audio_mute_ranges.is_empty() {
        encode_silent_aac_frame()
    } else {
        None
    };

    let audio_track_names: Vec<&str> = tracks
        .iter()
        .filter(|t| !t.is_video)
        .map(|t| t.handler_name.as_str())
        .collect();
    let has_master_and_stems = audio_track_names.len() >= 2
        && audio_track_names
            .first()
            .is_some_and(|n| is_mix_track_name(n));
    let needs_mix_burn_in = has_master_and_stems
        && (!spec.muted_audio_tracks.is_empty()
            || !spec.track_volumes.is_empty()
            || !spec.audio_mute_ranges.is_empty());

    let mut burned_master: Option<(Vec<MuxedSample>, u64, Vec<u8>)> = None;
    if needs_mix_burn_in {
        let stems = crate::player::decode_audio_tracks_for_export(src_path, spec.end_secs);
        let any_audible_stem = stems.iter().enumerate().any(|(stem_idx, (_, pcm))| {
            !spec.muted_audio_tracks.contains(&stem_idx)
                && !pcm.is_empty()
                && spec
                    .track_volumes
                    .iter()
                    .find(|&&(idx, _)| idx == stem_idx)
                    .map(|&(_, g)| g > 0.001)
                    .unwrap_or(true)
        });
        if any_audible_stem {
            let mut seg_pcms: Vec<u8> = Vec::new();
            for &(_, _, actual_start_secs, actual_end_secs) in &vid_segments {
                let s_frame = (actual_start_secs.max(0.0) * 48_000.0) as usize;
                let e_frame = ((actual_end_secs.max(actual_start_secs) * 48_000.0) as usize).max(s_frame);
                let seg_frames = e_frame - s_frame;
                if seg_frames == 0 {
                    continue;
                }
                let seg_bytes = seg_frames * 4;
                let mut stem_layers: Vec<Vec<u8>> = Vec::new();
                for (stem_idx, (_, pcm)) in stems.iter().enumerate() {
                    if spec.muted_audio_tracks.contains(&stem_idx) || pcm.is_empty() {
                        continue;
                    }
                    let gain = spec
                        .track_volumes
                        .iter()
                        .find(|&&(idx, _)| idx == stem_idx)
                        .map(|&(_, g)| g.clamp(0.0, 2.0))
                        .unwrap_or(1.0);
                    if gain <= 0.001 {
                        continue;
                    }
                    let mute_wins: Vec<(f32, f32)> = spec
                        .audio_mute_ranges
                        .iter()
                        .filter(|&&(ti, _, _)| ti == stem_idx)
                        .map(|&(_, ms, me)| (ms.min(me), ms.max(me)))
                        .collect();
                    let sb = (s_frame * 4).min(pcm.len());
                    let eb = (e_frame * 4).min(pcm.len());
                    if eb <= sb {
                        continue;
                    }
                    let slice = &pcm[sb..eb];
                    let mut layer = vec![0_u8; seg_bytes];
                    for (fi, (frame, dst)) in slice
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(layer.as_chunks_mut::<4>().0.iter_mut())
                        .enumerate()
                    {
                        let t_sec = actual_start_secs + (fi as f32 / 48_000.0);
                        if mute_wins.iter().any(|&(ms, me)| t_sec >= ms && t_sec < me) {
                            continue;
                        }
                        let l = (i16::from_le_bytes([frame[0], frame[1]]) as f32 * gain)
                            .round()
                            .clamp(i16::MIN as f32, i16::MAX as f32)
                            as i16;
                        let r = (i16::from_le_bytes([frame[2], frame[3]]) as f32 * gain)
                            .round()
                            .clamp(i16::MIN as f32, i16::MAX as f32)
                            as i16;
                        let lb = l.to_le_bytes();
                        let rb = r.to_le_bytes();
                        dst[0] = lb[0];
                        dst[1] = lb[1];
                        dst[2] = rb[0];
                        dst[3] = rb[1];
                    }
                    stem_layers.push(layer);
                }
                let layer_refs: Vec<&[u8]> = stem_layers.iter().map(|v| v.as_slice()).collect();
                let mixed = mix_pcm_layers(&layer_refs);
                if mixed.is_empty() {
                    seg_pcms.resize(seg_pcms.len() + seg_bytes, 0);
                } else {
                    seg_pcms.extend_from_slice(&mixed);
                }
            }
            if !seg_pcms.is_empty() {
                if let Ok((samples, ticks, stsd)) = write_encoded_audio_pcm_bitrate(&mut f, &seg_pcms, 24_000) {
                    if !samples.is_empty() {
                        burned_master = Some((samples, ticks, stsd));
                    }
                }
            }
        }
    }

    let mut out_tracks_samples: Vec<(usize, Vec<MuxedSample>, u64)> = Vec::new();
    let mut audio_ordinal = 0_usize;
    for (t_idx, tr) in tracks.iter().enumerate() {
        if !tr.is_video {
            if has_master_and_stems && audio_ordinal == 0 && needs_mix_burn_in {
                audio_ordinal += 1;
                continue;
            }
            let cur_ord = if has_master_and_stems {
                audio_ordinal.saturating_sub(1)
            } else {
                audio_ordinal
            };
            audio_ordinal += 1;
            if spec.muted_audio_tracks.contains(&cur_ord) {
                continue;
            }
            let mute_wins: Vec<(f32, f32)> = spec
                .audio_mute_ranges
                .iter()
                .filter(|&&(ao, _, _)| ao == cur_ord)
                .map(|&(_, ms, me)| (ms.min(me), ms.max(me)))
                .collect();

            let mut copied = Vec::new();
            let mut total_ticks = 0_u64;
            let mut cum_target_ticks = 0_u64;
            for &(_, _, actual_start_secs, actual_end_secs) in &vid_segments {
                let t_start = (actual_start_secs * tr.timescale as f32) as u64;
                let seg_dur_ticks =
                    ((actual_end_secs - actual_start_secs).max(0.0) * tr.timescale as f32).round() as u64;
                cum_target_ticks += seg_dur_ticks;
                let t_end = t_start.saturating_add(cum_target_ticks.saturating_sub(total_ticks));
                let mut a = 0_u64;
                let mut from_i = tr.samples.len();
                let mut to_i = tr.samples.len();
                let mut found_from = false;
                let mut from_ticks = 0_u64;
                for (i, s) in tr.samples.iter().enumerate() {
                    if !found_from && a + s.duration_ticks as u64 > t_start {
                        from_i = i;
                        from_ticks = a;
                        found_from = true;
                    }
                    a += s.duration_ticks as u64;
                    if a >= t_end {
                        to_i = i + 1;
                        break;
                    }
                }
                let to_i = to_i.max(from_i);
                let is_aac = tr.stsd_box.windows(4).any(|w| w == b"mp4a");
                let mut cur_t = from_ticks;
                for s in &tr.samples[from_i..to_i] {
                    let sample_sec = cur_t as f32 / tr.timescale.max(1) as f32;
                    cur_t += s.duration_ticks as u64;
                    let muted_here = mute_wins
                        .iter()
                        .any(|&(ms, me)| sample_sec >= ms && sample_sec < me);
                    if muted_here {
                        if is_aac {
                            if let Some(ref sil) = silent_aac {
                                let new_off = f.stream_position().map_err(|e| e.to_string())?;
                                f.write_all(sil).map_err(|e| e.to_string())?;
                                copied.push(MuxedSample {
                                    offset: new_off,
                                    size: sil.len() as u32,
                                    duration_ticks: s.duration_ticks,
                                    cts_offset: s.cts_offset,
                                    is_sync: s.is_sync,
                                });
                                total_ticks += s.duration_ticks as u64;
                                continue;
                            }
                        } else if s.size > 0 {
                            let new_off = f.stream_position().map_err(|e| e.to_string())?;
                            let sil_pcm = vec![0_u8; s.size as usize];
                            f.write_all(&sil_pcm).map_err(|e| e.to_string())?;
                            copied.push(MuxedSample {
                                offset: new_off,
                                size: s.size,
                                duration_ticks: s.duration_ticks,
                                cts_offset: s.cts_offset,
                                is_sync: s.is_sync,
                            });
                            total_ticks += s.duration_ticks as u64;
                            continue;
                        }
                    }
                    if spec
                        .cancel
                        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                    {
                        return Err("Cancelled".to_owned());
                    }
                    if spec
                    .cancel
                    .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                {
                    return Err("Cancelled".to_owned());
                }
                if s.offset.saturating_add(s.size as u64) <= src_len {
                        let new_off = copy_src_sample(
                            &mut src_reader,
                            &mut src_pos,
                            s.offset,
                            s.size,
                            &mut f,
                            &mut copy_buf,
                        )?;
                        copied.push(MuxedSample {
                            offset: new_off,
                            size: s.size,
                            duration_ticks: s.duration_ticks,
                            cts_offset: s.cts_offset,
                            is_sync: s.is_sync,
                        });
                        total_ticks += s.duration_ticks as u64;
                    }
                }
            }
            out_tracks_samples.push((t_idx, copied, total_ticks));
            continue;
        }

        let mut copied = Vec::new();
        let mut total_ticks = 0_u64;
        for &(s_from, s_to, _, _) in &vid_segments {
            for s in &tr.samples[s_from..s_to] {
                if spec
                    .cancel
                    .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
                {
                    return Err("Cancelled".to_owned());
                }
                if s.offset.saturating_add(s.size as u64) <= src_len {
                    let new_off = copy_src_sample(
                        &mut src_reader,
                        &mut src_pos,
                        s.offset,
                        s.size,
                        &mut f,
                        &mut copy_buf,
                    )?;
                    copied.push(MuxedSample {
                        offset: new_off,
                        size: s.size,
                        duration_ticks: s.duration_ticks,
                        cts_offset: s.cts_offset,
                        is_sync: s.is_sync,
                    });
                    total_ticks += s.duration_ticks as u64;
                }
            }
        }
        out_tracks_samples.push((t_idx, copied, total_ticks));
    }

    finish_mdat(&mut f, mdat_pos)?;

    let movie_timescale = 1000_u32;
    let vid_ticks_out = out_tracks_samples
        .iter()
        .find(|(ti, _, _)| *ti == vid_idx)
        .map(|(_, _, tk)| *tk)
        .unwrap_or(0);
    let movie_dur_ms = ((vid_ticks_out * movie_timescale as u64) / vid.timescale as u64).max(1) as u32;

    let mut moov_body = Vec::new();
    let extra_master = usize::from(burned_master.is_some());
    moov_body.extend_from_slice(&build_mvhd(
        movie_timescale,
        movie_dur_ms,
        (tracks.len() + extra_master + 1) as u32,
    ));

    if spec.vertical_9_16 {
        return Err("9:16 vertical crop requires transcoding".to_owned());
    }
    let (out_w, out_h) = (vid.width, vid.height);

    let mut next_tid = 1_u32;
    let out_audio_count = out_tracks_samples
        .iter()
        .filter(|(ti, s, _)| !tracks[*ti].is_video && !s.is_empty())
        .count()
        + usize::from(burned_master.is_some());
    for (t_idx, samples_out, ticks_out) in out_tracks_samples {
        if samples_out.is_empty() {
            continue;
        }
        let tr = &tracks[t_idx];
        let dur_ms = ((ticks_out * movie_timescale as u64) / tr.timescale as u64).max(1) as u32;
        if tr.is_video {
            let stsd_with_pasp = ensure_video_stsd_pasp(&tr.stsd_box);
            moov_body.extend_from_slice(&build_video_trak(
                next_tid,
                dur_ms,
                tr.timescale,
                ticks_out as u32,
                out_w,
                out_h,
                &stsd_with_pasp,
                &samples_out,
            ));
            next_tid += 1;
            if let Some((ref bm_samples, bm_ticks, ref bm_stsd)) = burned_master {
                let bm_dur_ms = ((bm_ticks * movie_timescale as u64) / 48_000).max(1) as u32;
                moov_body.extend_from_slice(&build_audio_trak(
                    next_tid,
                    bm_dur_ms,
                    48_000,
                    bm_ticks as u32,
                    bm_stsd,
                    bm_samples,
                    MIX_TRACK_NAME.as_bytes(),
                    true,
                    0,
                ));
                next_tid += 1;
            }
        } else {
            let is_mix = is_mix_track_name(&tr.handler_name);
            let enabled = out_audio_count == 1 || is_mix;
            let alt_group = if is_mix { 0 } else { 1 };
            moov_body.extend_from_slice(&build_audio_trak(
                next_tid,
                dur_ms,
                tr.timescale,
                ticks_out as u32,
                &tr.stsd_box,
                &samples_out,
                if tr.handler_name.is_empty() {
                    b"Rewind Audio"
                } else {
                    tr.handler_name.as_bytes()
                },
                enabled,
                alt_group,
            ));
            next_tid += 1;
        }
    }

    write_box(&mut f, *b"moov", &moov_body).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    drop(f);

    drop(src_reader);
    probe_mp4_metadata(&tmp_dst).map_err(|e| format!("verify trimmed mp4: {e}"))?;
    let bak_path = std::path::PathBuf::from(format!("{}.bak", dst_path.to_string_lossy()));
    let mut moved_to_bak = false;
    if dst_path.exists() {
        let _ = fs::remove_file(&bak_path);
        fs::rename(dst_path, &bak_path).map_err(|e| format!("rename trimmed mp4: {e}"))?;
        moved_to_bak = true;
    }
    if let Err(e) = fs::rename(&tmp_dst, dst_path) {
        if moved_to_bak {
            let _ = fs::rename(&bak_path, dst_path);
        }
        return Err(format!("rename trimmed mp4: {e}"));
    }
    if moved_to_bak {
        let _ = fs::remove_file(&bak_path);
    }
    tmp_guard.0 = None;
    probe_mp4_metadata(dst_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_video_stsd_pasp_injects_only_when_missing() {
        let with_pasp = build_video_stsd(VideoCodec::Av1, 1920, 1080, &[], &[], &[]);
        assert_eq!(ensure_video_stsd_pasp(&with_pasp), with_pasp);

        // Build an stsd without the trailing 16-byte pasp box.
        let mut without_pasp = with_pasp[..with_pasp.len() - 16].to_vec();
        let stsd_sz = (be_u32(&without_pasp, 0) - 16).to_be_bytes();
        let entry_sz = (be_u32(&without_pasp, 16) - 16).to_be_bytes();
        without_pasp[0..4].copy_from_slice(&stsd_sz);
        without_pasp[16..20].copy_from_slice(&entry_sz);

        let fixed = ensure_video_stsd_pasp(&without_pasp);
        assert_eq!(fixed, with_pasp);
    }

    fn test_video_packet(
        codec: VideoCodec,
        i: usize,
        idr: bool,
        pts: i64,
        dur: i64,
    ) -> EncodedPacket {
        let mut data: Vec<u8> = match codec {
            VideoCodec::H264 => {
                if idr {
                    vec![
                        0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, 0x9A, 0x74, 0x05, 0x01, 0xE8, 0x80,
                        0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80,
                        0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21, 0xA0,
                    ]
                } else {
                    vec![0, 0, 0, 1, 0x41, 0x9A]
                }
            }
            VideoCodec::Hevc => {
                if idr {
                    vec![
                        0, 0, 0, 1, 0x40, 0x01, 0x0C, // VPS (type 32)
                        0, 0, 0, 1, 0x42, 0x01, 0x01, // SPS (type 33)
                        0, 0, 0, 1, 0x44, 0x01, 0xC0, // PPS (type 34)
                        0, 0, 0, 1, 0x26, 0x01, 0xAF, // IDR_W_RADL (type 19)
                    ]
                } else {
                    vec![0, 0, 0, 1, 0x02, 0x01, 0xD0] // TRAIL_R (type 1)
                }
            }
            VideoCodec::Av1 => vec![0x0A, 0x00, 0x00, 0x00],
        };
        data.extend_from_slice(&(i as u32).to_be_bytes());
        EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: dur,
            is_idr_keyframe: idr,
            data: data.into(),
        }
    }

    fn test_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rewind_remuxer_{label}_{}_{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn mkv_remux_to_mp4_preserves_video_and_audio() {
        let dir = test_temp_dir("mkv_roundtrip");
        let fps = 30_u32;
        let frame_dur = 10_000_000_i64 / fps as i64;
        let mut pkts: Vec<EncodedPacket> = (0..60)
            .map(|i| test_video_packet(VideoCodec::H264, i, i % 15 == 0, i as i64 * frame_dur, frame_dur))
            .collect();
        for track in [PacketTrack::GameAudio, PacketTrack::MicAudio] {
            pkts.push(EncodedPacket {
                track,
                pts_100ns: 0,
                dts_100ns: 0,
                duration_100ns: 20_000_000,
                is_idr_keyframe: true,
                data: vec![0_u8; 2 * 48_000 * 4].into(),
            });
        }
        let mkv = dir.join("clip.mkv");
        mux_packets_to_file(
            &mkv,
            &pkts,
            640,
            360,
            fps,
            VideoCodec::H264,
            ContainerFormat::Mkv,
            true,
        )
        .expect("mux mkv");

        let mp4 = dir.join("clip.mp4");
        let meta = remux_mkv_to_mp4(&mkv, &mp4, None).expect("remux mkv to mp4");
        assert_eq!(meta.width, 640);
        assert_eq!(meta.height, 360);
        assert_eq!(meta.fps, fps);
        assert!(
            (meta.duration_secs - 2.0).abs() < 0.1,
            "dur={}",
            meta.duration_secs
        );
        assert_eq!(meta.track_count, 3, "video + mix + mic");
        assert_eq!(
            probe_mp4_audio_track_names(&mp4),
            vec![MIX_TRACK_NAME.to_owned(), "Microphone".to_owned()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mkv_remux_roundtrips_hevc_and_av1() {
        for codec in [VideoCodec::Hevc, VideoCodec::Av1] {
            let dir = test_temp_dir("mkv_codec");
            let fps = 30_u32;
            let frame_dur = 10_000_000_i64 / fps as i64;
            let pkts: Vec<EncodedPacket> = (0..30)
                .map(|i| {
                    test_video_packet(codec, i, i % 10 == 0, i as i64 * frame_dur, frame_dur)
                })
                .collect();
            let mkv = dir.join("clip.mkv");
            mux_packets_to_file(
                &mkv,
                &pkts,
                320,
                240,
                fps,
                codec,
                ContainerFormat::Mkv,
                false,
            )
            .expect("mux mkv");
            let mp4 = dir.join("clip.mp4");
            let meta = remux_mkv_to_mp4(&mkv, &mp4, None).expect("remux mkv to mp4");
            assert_eq!(meta.width, 320);
            assert_eq!(meta.height, 240);
            assert_eq!(meta.fps, fps);
            assert!(
                (meta.duration_secs - 1.0).abs() < 0.1,
                "codec={codec:?} dur={}",
                meta.duration_secs
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn mkv_edit_trim_auto_remuxes() {
        let dir = test_temp_dir("mkv_trim");
        let fps = 30_u32;
        let frame_dur = 10_000_000_i64 / fps as i64;
        let pkts: Vec<EncodedPacket> = (0..60)
            .map(|i| test_video_packet(VideoCodec::H264, i, i % 15 == 0, i as i64 * frame_dur, frame_dur))
            .collect();
        let mkv = dir.join("clip.mkv");
        mux_packets_to_file(
            &mkv,
            &pkts,
            640,
            360,
            fps,
            VideoCodec::H264,
            ContainerFormat::Mkv,
            false,
        )
        .expect("mux mkv");

        let trimmed = dir.join("trimmed.mp4");
        let spec = ClipEditSpec {
            start_secs: 0.5,
            end_secs: 1.5,
            ..Default::default()
        };
        let meta = edit_mp4_lossless(&mkv, &trimmed, &spec).expect("trim mkv via remux");
        assert!(
            meta.duration_secs > 0.5 && meta.duration_secs < 1.6,
            "trimmed dur={}",
            meta.duration_secs
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remux_120fps_cfr_timestamps_produce_exact_750_tick_stts() {
        let mut pkts = Vec::with_capacity(120);
        for i in 0..120_i64 {
            let pts = ((i as i128 * 10_000_000) / 120) as i64;
            pkts.push(EncodedPacket {
                track: PacketTrack::Video,
                pts_100ns: pts,
                dts_100ns: pts,
                duration_100ns: 83_333,
                is_idr_keyframe: i == 0,
                data: vec![0, 0, 0, 1, 0x65, 0x88].into(),
            });
        }
        let dir = std::env::temp_dir().join(format!(
            "rewind_remux_120_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("cfr120.mp4");
        mux_packets_to_mp4(&out, &pkts, 1920, 1080, 120, VideoCodec::H264, false)
            .expect("mux_packets_to_mp4");
        let meta = probe_mp4_metadata(&out).expect("probe_mp4_metadata");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(meta.fps, 120);
        assert!((meta.duration_secs - 1.0).abs() < 0.002, "dur={}", meta.duration_secs);
    }
}
