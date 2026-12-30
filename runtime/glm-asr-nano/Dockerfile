FROM python:3.11-slim

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    DEFAULT_MODEL=zai-org/GLM-ASR-Nano-2512

RUN apt-get update && apt-get install -y --no-install-recommends \
    ffmpeg libsndfile1 git \
    && rm -rf /var/lib/apt/lists/*

RUN pip install --no-cache-dir \
    --index-url https://download.pytorch.org/whl/cu124 \
    torch==2.5.1 torchaudio==2.5.1 \
    && pip install --no-cache-dir \
    "git+https://github.com/huggingface/transformers.git" \
    soundfile soxr numpy accelerate huggingface_hub

WORKDIR /app
COPY transcribe.py /app/transcribe.py

ENTRYPOINT ["python", "/app/transcribe.py"]
