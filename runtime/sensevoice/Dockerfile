FROM pytorch/pytorch:2.5.1-cuda12.4-cudnn9-runtime

ENV DEBIAN_FRONTEND=noninteractive \
    PYTHONUNBUFFERED=1 \
    DEFAULT_MODEL=FunAudioLLM/SenseVoiceSmall

RUN apt-get update && apt-get install -y --no-install-recommends \
    ffmpeg libsndfile1 git \
    && rm -rf /var/lib/apt/lists/*

RUN pip install --no-cache-dir \
    funasr modelscope soundfile numpy huggingface_hub

WORKDIR /app
COPY transcribe.py /app/transcribe.py

ENTRYPOINT ["python", "/app/transcribe.py"]
