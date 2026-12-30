# Shared base Dockerfile for Cohere Transcribe 2 (2B) and Nano (0.45B).
# Pass --build-arg DEFAULT_MODEL=CohereLabs/cohere-transcribe-2.0-nano for the Nano image.
FROM python:3.11-slim

ARG DEFAULT_MODEL=CohereLabs/cohere-transcribe-2.0
ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    DEFAULT_MODEL=${DEFAULT_MODEL} \
    DEFAULT_ENGINE=cohere-transcribe2

RUN apt-get update && apt-get install -y --no-install-recommends \
    ffmpeg libsndfile1 git \
    && rm -rf /var/lib/apt/lists/*

RUN pip install --no-cache-dir \
    --index-url https://download.pytorch.org/whl/cu124 \
    torch==2.5.1 torchaudio==2.5.1 \
    && pip install --no-cache-dir \
    "transformers[torch,audio]>=5.27.0" \
    soundfile numpy accelerate huggingface_hub

WORKDIR /app
COPY transcribe.py /app/transcribe.py

ENTRYPOINT ["python", "/app/transcribe.py"]
