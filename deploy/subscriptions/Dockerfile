FROM node:22-bookworm AS frontend
WORKDIR /src
COPY frontend/ frontend/
COPY submission_strategy/jfr/web/static/ submission_strategy/jfr/web/static/
WORKDIR /src/frontend
RUN npm install -g pnpm@10 && pnpm install --frozen-lockfile && pnpm run build

FROM rust:bookworm AS engine
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-dev cmake python3 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY engine/ engine/
COPY submission_strategy/data/ submission_strategy/data/
COPY Local_Rag/rag/skills/ Local_Rag/rag/skills/
COPY desktop/scripts/stage-onnxruntime.sh desktop/scripts/
RUN bash desktop/scripts/stage-onnxruntime.sh x86_64-unknown-linux-gnu
RUN cd engine && cargo test --release --locked -p labui-api --test subscriptions && cargo build --release --locked -p labui-engine

FROM python:3.12-slim-bookworm AS models
WORKDIR /build
RUN pip install --no-cache-dir --index-url https://download.pytorch.org/whl/cpu torch==2.15.0 && pip install --no-cache-dir sentence-transformers==5.7.0 transformers==4.57.6 onnx onnxruntime
COPY tests-parity/export_specter_onnx.py deploy/subscriptions/models.py ./
RUN OMP_NUM_THREADS=2 python models.py

FROM python:3.12-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends libgomp1 libfontconfig1 ca-certificates && rm -rf /var/lib/apt/lists/* && useradd --uid 10001 --create-home labui && install -d -o labui -g labui -m 0700 /data
WORKDIR /app
COPY --from=engine /src/engine/target/release/labui-engine /usr/local/bin/
COPY --from=engine /src/desktop/binaries/onnxruntime/libonnxruntime.so /usr/local/bin/
COPY --from=engine /src/Local_Rag/rag/skills/ /app/writing-standards/
COPY --from=models /models/ /usr/local/bin/models/
COPY --from=frontend /src/frontend/dist/ /app/frontend/
COPY deploy/subscriptions/worker.py /app/
USER labui
EXPOSE 8080
CMD ["python","/app/worker.py"]
