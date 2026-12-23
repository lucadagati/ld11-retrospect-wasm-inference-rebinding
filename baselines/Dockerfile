FROM python:3.12-slim
RUN pip install --no-cache-dir ai-edge-litert numpy
COPY infer.py /infer.py
ENTRYPOINT ["python", "/infer.py"]
