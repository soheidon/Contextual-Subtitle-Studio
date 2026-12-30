FROM pytorch/pytorch:2.5.1-cuda12.4-cudnn9-runtime

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    ENABLE_DIARIZATION=false

RUN apt-get update && apt-get install -y --no-install-recommends \
    ffmpeg libsndfile1 git \
    && rm -rf /var/lib/apt/lists/*

RUN pip install --no-cache-dir \
    soundfile numpy "huggingface_hub<1.0" \
    kaldiio kaldi_native_fbank sentencepiece cn2an textgrid \
    "transformers==4.51.3" \
    && pip install --no-cache-dir --no-deps "peft==0.13.2" \
    && git clone --depth 1 https://github.com/FireRedTeam/FireRedASR2S.git /opt/FireRedASR2S

WORKDIR /app
COPY transcribe.py /app/transcribe.py

ENTRYPOINT ["python", "/app/transcribe.py"]
