#!/usr/bin/env bash
# Make degraded copies of a fixed LibriSpeech subset (volume, noise, a
# competing talker, speed, telephone, lossy codecs, echo, silence, 8-bit) as
# raw 16 kHz mono s16le PCM, for `gtscribe bench`.
#
# usage: make-variants.sh <manifest.tsv> <output dir> [every Nth line=13] [clips=200]
#
# <manifest.tsv> is the one written by prepare-librispeech.sh. The subset is
# every Nth line starting with the first (with the defaults: 200 clips, all 40
# test-clean speakers). Output:
#   <out>/<condition>/pcm/<id>.pcm
#   <out>/<condition>/manifest.tsv   id, pcm/<id>.pcm, reference, condition
#   <out>/all.tsv                    every condition, id <id>@<condition>
# Existing files are kept, so an interrupted run can be restarted.
#
# Noise and talker levels: signal-to-noise ratios are relative to the whole
# clip's mean level (ffmpeg volumedetect). The competing talker is another
# clip from the same manifest, half the list away (so another speaker),
# looped to length.
set -euo pipefail
man=$1; out=$2; step=${3:-13}; count=${4:-200}
src=$(cd "$(dirname "$man")" && pwd)
mkdir -p "$out"

conds=(clean
  vol-10 vol-20 vol-30 vol-40 vol-50 vol+10 vol+20
  white-20 white-10 white-5 white-0 pink-20 pink-10 pink-5 pink-0
  talker-10 talker-0
  speed-0.8 speed-1.25 speed-1.5 speed-2.0
  phone gsm mp3-32k mp3-16k opus-12k opus-6k
  echo-light echo-heavy silence-3s 8bit)

raw=(-f s16le -ar 16000 -ac 1)
pcm_out=(-ar 16000 -ac 1 -c:a pcm_s16le -f s16le)
ff() { ffmpeg -nostdin -hide_banner -loglevel error -y "$@"; }
# Mean level in dB of the input given by the arguments.
level() { ffmpeg -nostdin -hide_banner "$@" -af volumedetect -f null - 2>&1 | sed -n 's/.*mean_volume: \(.*\) dB/\1/p'; }
gain() { awk -v s="$1" -v snr="$2" -v n="$3" 'BEGIN { printf "%.2f", s - snr - n }'; }
band='highpass=f=300,highpass=f=300,lowpass=f=3400,lowpass=f=3400'

declare -A noise_level
for c in white pink; do
  noise_level[$c]=$(level -f lavfi -i "anoisesrc=color=$c:amplitude=0.5:seed=1:sample_rate=16000:duration=60")
done

mapfile -t lines < "$man"
total=${#lines[@]}
subset=()
for ((i = 0; i < total && ${#subset[@]} < count; i += step)); do subset+=("$i"); done

make() { # condition, input pcm, output pcm, clip index
  local c=$1 in=$2 o=$3 i=$4
  case $c in
    clean) cp "$in" "$o" ;;
    vol*) ff "${raw[@]}" -i "$in" -af "volume=${c#vol}dB" "${pcm_out[@]}" "$o" ;;
    white-* | pink-*)
      local color=${c%-*} snr=${c#*-} g
      g=$(gain "$(level "${raw[@]}" -i "$in")" "$snr" "${noise_level[$color]}")
      ff "${raw[@]}" -i "$in" -f lavfi -i "anoisesrc=color=$color:amplitude=0.5:seed=$((i + 1)):sample_rate=16000" \
        -filter_complex "[1]volume=${g}dB[n];[0][n]amix=inputs=2:duration=first:normalize=0" "${pcm_out[@]}" "$o" ;;
    talker-*)
      local snr=${c#*-} other g
      other=$src/$(cut -f2 <<< "${lines[$(((i + total / 2) % total))]}")
      g=$(gain "$(level "${raw[@]}" -i "$in")" "$snr" "$(level "${raw[@]}" -i "$other")")
      ff "${raw[@]}" -i "$in" -stream_loop -1 "${raw[@]}" -i "$other" \
        -filter_complex "[1]volume=${g}dB[n];[0][n]amix=inputs=2:duration=first:normalize=0" "${pcm_out[@]}" "$o" ;;
    speed-*) ff "${raw[@]}" -i "$in" -af "atempo=${c#speed-}" "${pcm_out[@]}" "$o" ;;
    phone) ff "${raw[@]}" -i "$in" -af "$band,aresample=8000,aresample=16000" "${pcm_out[@]}" "$o" ;;
    gsm)
      ff "${raw[@]}" -i "$in" -af "$band" -ar 8000 -c:a libgsm -f gsm - |
        ff -f gsm -i - "${pcm_out[@]}" "$o" ;;
    mp3-*)
      ff "${raw[@]}" -i "$in" -c:a libmp3lame -b:a "${c#mp3-}" -f mp3 - |
        ff -f mp3 -i - "${pcm_out[@]}" "$o" ;;
    opus-*)
      ff "${raw[@]}" -i "$in" -c:a libopus -b:a "${c#opus-}" -f ogg - |
        ff -f ogg -i - "${pcm_out[@]}" "$o" ;;
    echo-light) ff "${raw[@]}" -i "$in" -af 'aecho=0.8:0.8:30|70:0.3|0.2' "${pcm_out[@]}" "$o" ;;
    echo-heavy) ff "${raw[@]}" -i "$in" -af 'aecho=0.8:0.7:60|130|210|320:0.5|0.4|0.3|0.25' "${pcm_out[@]}" "$o" ;;
    silence-3s) ff "${raw[@]}" -i "$in" -af 'adelay=3000:all=1,apad=pad_dur=3' "${pcm_out[@]}" "$o" ;;
    8bit) ff "${raw[@]}" -i "$in" -af 'aformat=sample_fmts=u8' "${pcm_out[@]}" "$o" ;;
    *) echo "unknown condition $c" >&2; exit 1 ;;
  esac
}

condition() {
  local c=$1 i id path ref o
  mkdir -p "$out/$c/pcm"
  : > "$out/$c/manifest.tsv"
  for i in "${subset[@]}"; do
    IFS=$'\t' read -r id path ref _ <<< "${lines[$i]}"
    o=$out/$c/pcm/$id.pcm
    if [ ! -s "$o" ]; then
      make "$c" "$src/$path" "$o.tmp" "$i"
      mv "$o.tmp" "$o"
    fi
    printf '%s\tpcm/%s.pcm\t%s\t%s\n' "$id" "$id" "$ref" "$c" >> "$out/$c/manifest.tsv"
  done
  echo "$c: $(wc -l < "$out/$c/manifest.tsv") clips" >&2
}

# One condition per CPU at a time.
par=$(nproc)
for c in "${conds[@]}"; do
  condition "$c" &
  while [ "$(jobs -rp | wc -l)" -ge "$par" ]; do wait -n; done
done
wait

: > "$out/all.tsv"
for c in "${conds[@]}"; do
  [ "$(wc -l < "$out/$c/manifest.tsv")" -eq "${#subset[@]}" ] || { echo "$c is incomplete" >&2; exit 1; }
  awk -F'\t' -v OFS='\t' -v c="$c" '{ print $1 "@" c, c "/" $2, $3, c }' "$out/$c/manifest.tsv" >> "$out/all.tsv"
done
wc -l < "$out/all.tsv"
