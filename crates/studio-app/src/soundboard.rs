//! Stinger playback is opt-in. A project stores pad assignments and gain.
//! Only decoded samples and an opaque session handle enter the callback.
use super::*;
use std::time::Duration;

const RATE:usize=48_000;
const LIMIT:usize=20*RATE*2;
#[derive(Clone)]
struct Sample{id:String,pcm:Arc<[f32]>}
#[derive(Default,Clone)]
pub struct Bank{
    slots:Arc<Mutex<[Option<Sample>;9]>>,
    decode:Arc<Mutex<()>>,
}
fn lcg_noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    ((*seed >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
}

fn synth_click() -> Vec<f32> {
    use std::f32::consts::TAU;
    let n = (0.048 * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut seed = 0x1a2b_3c4du32;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let transient = (-t * 240.0).exp() * lcg_noise(&mut seed) * 0.45;
        let body = (-t * 110.0).exp() * ((TAU * 2250.0 * t).sin() * 0.32 + (TAU * 980.0 * t).sin() * 0.18);
        let fade = (t / 0.0008).min(1.0) * (((n - 1 - i) as f32) / 120.0).min(1.0);
        let s = ((transient + body) * fade).clamp(-0.98, 0.98);
        out.push(s * 0.96);
        out.push(s);
    }
    out
}

fn synth_confirm() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 0.30f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let notes = [(0.0f32, 1046.5f32, 0.30f32), (0.075f32, 1567.98f32, 0.28f32)];
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        for (j, &(start, hz, amp)) in notes.iter().enumerate() {
            let a = t - start;
            if a < 0.0 {
                continue;
            }
            let env = (a / 0.004).min(1.0) * (-a * 14.0).exp() * ((len - t) * 40.0).min(1.0);
            let p = TAU * hz * a;
            let tone = (p.sin() + 0.22 * (2.0 * p).sin()) * env * amp;
            if j == 0 {
                l += tone;
                r += tone * 0.85;
            } else {
                l += tone * 0.85;
                r += tone;
            }
        }
        out.push(l.clamp(-0.98, 0.98));
        out.push(r.clamp(-0.98, 0.98));
    }
    out
}

fn synth_send() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 0.20f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut phase = 0.0f32;
    let mut seed = 0x55aa_1234u32;
    let mut air = 0.0f32;
    for i in 0..n {
        let u = i as f32 / n as f32;
        let t = i as f32 / RATE as f32;
        let hz = 420.0 * (2.0f32).powf(u * 1.45);
        phase += TAU * hz / RATE as f32;
        let raw = lcg_noise(&mut seed);
        air = air * 0.72 + raw * 0.28;
        let env = (t / 0.008).min(1.0) * (1.0 - u).powf(1.4);
        let s = (0.36 * phase.sin() + 0.24 * air * u.sqrt()) * env;
        let pan = (u - 0.5) * 0.35;
        out.push((s * (1.0 - pan)).clamp(-0.98, 0.98));
        out.push((s * (1.0 + pan)).clamp(-0.98, 0.98));
    }
    out
}

fn synth_shutter() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 0.12f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut seed = 0x9988_7766u32;
    let mut prev = 0.0f32;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let raw = lcg_noise(&mut seed);
        let hp = raw - prev;
        prev = raw;
        let hit = |delay: f32, decay: f32, freq: f32| -> f32 {
            let a = t - delay;
            if a < 0.0 {
                return 0.0;
            }
            let e = (a / 0.001).min(1.0) * (-a * decay).exp();
            e * (0.38 * hp + 0.26 * (TAU * freq * a).sin())
        };
        let tail = ((len - t) * 80.0).min(1.0);
        let s = ((hit(0.0, 120.0, 1650.0) + hit(0.042, 160.0, 1180.0)) * tail).clamp(-0.98, 0.98);
        out.push(s);
        out.push(s * 0.94);
    }
    out
}

fn synth_swoosh() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 0.36f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut seed = 0x3141_5926u32;
    let mut lp1 = 0.0f32;
    let mut lp2 = 0.0f32;
    for i in 0..n {
        let u = i as f32 / n as f32;
        let x = lcg_noise(&mut seed);
        let cutoff = 0.03 + 0.26 * (std::f32::consts::PI * u).sin();
        lp1 += cutoff * (x - lp1);
        lp2 += (cutoff * 0.55) * (lp1 - lp2);
        let band = lp1 - lp2;
        let env = (std::f32::consts::PI * u).sin().powf(1.3);
        let pan = 0.35 * (TAU * 0.5 * (u - 0.5)).sin();
        let s = band * env * 1.45;
        out.push((s * (0.9 - pan)).clamp(-0.98, 0.98));
        out.push((s * (0.9 + pan)).clamp(-0.98, 0.98));
    }
    out
}

fn synth_thock() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 0.11f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut phase = 0.0f32;
    let mut seed = 0x2718_2818u32;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let hz = 135.0 + 180.0 * (-t * 48.0).exp();
        phase += TAU * hz / RATE as f32;
        let env = (t / 0.0018).min(1.0) * (-t * 42.0).exp() * ((len - t) * 70.0).min(1.0);
        let click = (-t * 280.0).exp() * lcg_noise(&mut seed) * 0.22;
        let s = (0.58 * phase.sin() * env + click).clamp(-0.98, 0.98);
        out.push(s);
        out.push(s);
    }
    out
}

fn synth_riser() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 1.8f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut phase = 0.0f32;
    let mut phase2 = 0.0f32;
    let mut seed = 0x1357_9bdfu32;
    for i in 0..n {
        let u = i as f32 / n as f32;
        let hz = 110.0 * (2.0f32).powf(u * 2.8);
        phase += TAU * hz / RATE as f32;
        phase2 += TAU * (hz * 1.503) / RATE as f32;
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = ((seed >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0;
        let env = u.powi(2) * ((1.0 - u) * 35.0).min(1.0);
        let core = 0.42 * phase.sin() + 0.20 * phase2.sin() + 0.14 * noise * u;
        let pan = 0.18 * (u * TAU * 1.5).sin();
        out.push((core * env * (0.9 - pan)).clamp(-0.98, 0.98));
        out.push((core * env * (0.9 + pan)).clamp(-0.98, 0.98));
    }
    out
}

fn synth_impact() -> Vec<f32> {
    use std::f32::consts::TAU;
    let len = 1.1f32;
    let n = (len * RATE as f32) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut phase = 0.0f32;
    let mut seed = 0x2468_ace1u32;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let hz = 38.0 + 130.0 * (-t * 14.0).exp();
        phase += TAU * hz / RATE as f32;
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = ((seed >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0;
        let sub_env = (t / 0.004).min(1.0) * (-t * 3.8).exp() * ((len - t) * 40.0).min(1.0);
        let hit_env = (-t * 28.0).exp();
        let s = (0.72 * phase.sin() * sub_env + 0.28 * noise * hit_env).clamp(-0.98, 0.98);
        out.push(s);
        out.push(s);
    }
    out
}

fn synth(id:&str)->StudioResult<Vec<f32>>{
    match id {
        "click" => return Ok(synth_click()),
        "confirm" => return Ok(synth_confirm()),
        "send" => return Ok(synth_send()),
        "shutter" => return Ok(synth_shutter()),
        "swoosh" => return Ok(synth_swoosh()),
        "thock" => return Ok(synth_thock()),
        "riser" => return Ok(synth_riser()),
        "impact" => return Ok(synth_impact()),
        _ => {}
    }
    use std::f32::consts::TAU;
    let (len,tones):(_, &[(f32,f32,f32)])=match id{
        "signal"=>(1.05,&[(0.,523.25,0.22),(0.085,783.99,0.21),(0.17,1046.5,0.20)]),
        "button"=>(0.48,&[(0.,246.94,0.35),(0.04,739.99,0.18)]),
        "drop"=>(1.45,&[(0.,146.83,0.3),(0.16,110.,0.23),(0.39,73.42,0.36)]),
        "clear"=>(1.55,&[(0.,440.,0.25),(0.08,554.36,0.20),(0.16,659.25,0.18),(0.3,880.,0.12)]),
        _=>return Err("Choose a sound cue.".into())
    };
    let mut data=Vec::with_capacity(2*(len*RATE as f32) as usize);
    for i in 0..(len*RATE as f32)as usize{
        let t=i as f32/RATE as f32;
        let mut lr=[0f32;2];
        for (j,&(when,hz,amp)) in tones.iter().enumerate(){
            let a=t-when;if a<0.{continue;}
            let env=(a/0.006).min(1.)*(-5.*a/len).exp()*((len-t)*30.).min(1.);
            let phase=TAU*a*hz;
            let v=(phase.sin()+0.27*(2.*phase).sin()+0.1*(3.*phase).sin())*env*amp;
            lr[j%2]+=v;lr[1-j%2]+=v*0.86;
        }
        data.extend_from_slice(&lr);
    }
    Ok(data)
}
fn decode(file:String)->StudioResult<Vec<f32>>{
    security::validate_paths(&json!({"file":file}),&application_root()?)?;
    let mut proc=std::process::Command::new(crate::programs::find("ffmpeg"));
    proc.args(["-nostdin","-v","error","-threads","1","-filter_threads","1","-protocol_whitelist","file,pipe","-i"])
        .arg(file).args(["-t","20.01","-vn","-dn","-sn","-map","0:a:0","-ar","48000","-ac","2","-f","f32le","pipe:1"]);
    let bytes=ai_chat::bounded_output(proc,String::new(),Duration::from_secs(18),LIMIT*4+8)
        .map_err(|_|"Unable to read this audio. Choose a clip with sound and check FFmpeg.")?;
    if bytes.len()>LIMIT*4{return Err("Trim this sound to 20 seconds or less in Edit.".into());}
    if bytes.len()<80||bytes.len()%8!=0{return Err("This clip has no usable audio.".into());}
    let mut pcm:Vec<_>=bytes.chunks_exact(4).map(|b|f32::from_le_bytes(b.try_into().unwrap())).collect();
    let len=pcm.len();
    for (n,v) in pcm.iter_mut().enumerate(){
        if !v.is_finite(){return Err("This sound has invalid samples.".into());}
        *v=v.clamp(-1.,1.)*(n.min(len-1-n) as f32/240.).min(1.);
    }
    Ok(pcm)
}

impl Bank{
    fn clear(&self)->StudioResult<()>{
        *self.slots.lock().map_err(|_|"The soundboard is unavailable.")?=Default::default();
        Ok(())
    }
    fn load(&self,index:usize,args:Value)->StudioResult<Value>{
        let _guard=self.decode.lock().map_err(|_|"Wait for the last cue to load.")?;
        let pcm=if let Some(file)=args["file"].as_str(){decode(file.into())?}
            else{synth(args["sound"].as_str().unwrap_or(""))?};
        let id=uuid::Uuid::new_v4().to_string();
        let duration_ms=pcm.len()*1000/(RATE*2);
        let mut slots=self.slots.lock().map_err(|_|"The soundboard is unavailable.")?;
        slots[index]=Some(Sample{id:id.clone(),pcm:pcm.into()});
        Ok(json!({"id":id,"duration":duration_ms}))
    }
    fn command(&self,studio:&StudioState,action:&str,args:Value)->StudioResult<Value>{
        let slot=args["slot"].as_u64().filter(|&n|n<9).map(|n|n as usize);
        let sample=match action{
            "load"=>return self.load(slot.ok_or("Choose a pad.")?,args),
            "play"=>{
                let n=slot.ok_or("Choose a pad.")?;
                let gain=args["db"].as_f64().filter(|v|(-50.0..=0.0).contains(v)).ok_or("Choose a volume up to 0 dB.")?;
                let data=self.slots.lock().map_err(|_|"The soundboard is unavailable.")?[n].clone()
                    .filter(|c|args["id"]==c.id).ok_or("Load this sound again.")?;
                Some((n as u8,data.pcm,10.0f32.powf(gain as f32/20.0)))
            }
            "stop"=>None,
            "clear"=>{self.clear()?;None},
            _=>return Err("Unknown soundboard action.".into()),
        };
        studio.execute(move|i|match i.server.controller.backend_mut(){
            Backend::Native(b)=>{
                if let Some((n,pcm,gain))=sample{b.play_cue(n,pcm,gain)}else{b.stop_cues()}.map_err(|e|e.to_string())?;
                Ok(json!({"simulated":false}))
            },
            Backend::Mock(_)=>Ok(json!({"simulated":true}))
        })
    }
}
#[tauri::command]
pub async fn studio_sound(window:tauri::Window,bank:tauri::State<'_,Bank>,studio:tauri::State<'_,StudioState>,action:String,args:Value)->StudioResult<Value>{
    if window.label()!="main"{return Err("Use the soundboard from the main window.".into());}
    let studio=studio.inner().clone();let bank=bank.inner().clone();
    tauri::async_runtime::spawn_blocking(move||bank.command(&studio,&action,args)).await.map_err(|e|e.to_string())?
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn default_cues_are_audible_bounded_stereo(){
        for name in ["clear","button","signal","drop","click","confirm","send","shutter","swoosh","thock","riser","impact"]{
            let v=synth(name).unwrap();
            assert_eq!(v.len()%2,0,"{name}");assert!(!v.is_empty()&&v.len()<LIMIT,"{name}");
            assert!(v.iter().all(|n|n.is_finite()&&n.abs()<=1.),"{name}");
            assert!(v.iter().any(|n|n.abs()>0.08),"{name}");
        }
    }
}
