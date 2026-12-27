#!/usr/bin/env bash
# Compila whisper.cpp (tag fixa) e baixa o modelo multilíngue Base para .local-data/ (fora do Git).
set -euo pipefail
cd "$(dirname "$0")/.."
TAG="${WHISPER_TAG:-v1.7.6}"
MODEL_SHA256=60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe
mkdir -p .local-data/bin .local-data/models
model=.local-data/models/ggml-base.bin
[ -f "$model" ] || curl -fL -o "$model" https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin
echo "$MODEL_SHA256  $model" | sha256sum -c -
if [ ! -x .local-data/bin/whisper-cli ]; then
  src="$(mktemp -d /tmp/whisper.XXXXXX)"
  trap 'rm -rf "$src"' EXIT
  git clone -q --depth 1 --branch "$TAG" https://github.com/ggml-org/whisper.cpp "$src"
  build="cmake -S $src -B $src/build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF -DGGML_SSE42=ON -DGGML_AVX=OFF -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF -DGGML_BMI2=OFF && cmake --build $src/build -j 3 --target whisper-cli"
  if command -v cmake >/dev/null; then bash -c "$build"; else nix-shell -p cmake --run "$build"; fi
  cp "$src/build/bin/whisper-cli" .local-data/bin/
fi
echo "Pronto: .local-data/bin/whisper-cli e $model"
