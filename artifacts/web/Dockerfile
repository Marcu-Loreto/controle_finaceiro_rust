# syntax=docker/dockerfile:1
# Destino: linux/amd64 sem AVX (ex.: i5-520M). Não use target-cpu=native.
FROM rust:1.88-bookworm AS app-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
COPY migrations ./migrations
# Em VPS de 1 vCPU/pouca memória: --build-arg CARGO_BUILD_JOBS=1
ARG CARGO_BUILD_JOBS=2
RUN cargo build --release --locked -j "$CARGO_BUILD_JOBS"

FROM debian:bookworm-20241202-slim AS whisper-builder
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git cmake g++ make
RUN git clone --depth 1 --branch v1.7.6 https://github.com/ggml-org/whisper.cpp /w
RUN cmake -S /w -B /w/build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF \
    -DGGML_SSE42=ON -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF -DGGML_BMI2=OFF \
 && cmake --build /w/build -j 2 --target whisper-cli whisper-server
# O servidor de destino não tem AVX: falha a construção se alguma instrução AVX aparecer.
RUN for f in /w/build/bin/whisper-cli /w/build/bin/whisper-server; do \
      if objdump -d --no-show-raw-insn "$f" | grep -q '%ymm'; then echo "$f usa AVX" >&2; exit 1; fi; \
    done

FROM debian:bookworm-20241202-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg libstdc++6 && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 casa && mkdir -p /app /models && chown casa /models
WORKDIR /app
COPY --from=app-builder /src/target/release/casa-web /src/target/release/casa-worker /usr/local/bin/
COPY --from=whisper-builder /w/build/bin/whisper-cli /w/build/bin/whisper-server /usr/local/bin/
COPY static ./static
USER casa
ENV STATIC_DIR=/app/static PORT=8080
EXPOSE 8080
CMD ["casa-web"]
