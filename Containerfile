FROM docker.io/library/node:24.22.3-bookworm-slim
WORKDIR /app
COPY packaging/server/package.json packaging/server/package-lock.json ./
# A company CA is a build secret, never copied into the image.
# Podman forwards build-shell proxy variables without ARG/ENV image layers.
RUN --mount=type=secret,id=corp_ca \
    if [ -s /run/secrets/corp_ca ]; then export NODE_EXTRA_CA_CERTS=/run/secrets/corp_ca; fi; \
    npm ci --omit=dev --include=optional --no-audit --no-fund && \
    node node_modules/@openai/codex/bin/codex.js --version
RUN --mount=type=secret,id=corp_ca \
    if [ -s /run/secrets/corp_ca ]; then export NODE_EXTRA_CA_CERTS=/run/secrets/corp_ca; fi; \
    NODE_USE_ENV_PROXY=1 CAVEMAN_HOME=/opt/caveman CAVEMAN_TELEMETRY=0 node node_modules/@caveman-ai/cli/dist/index.js setup --install
RUN mkdir -p /etc/ssl/certs && node -e 'require("fs").writeFileSync("/etc/ssl/certs/ca-certificates.crt",require("tls").rootCertificates.join("\n")+"\n")'
COPY src/opencodex.ts /app/src/opencodex.ts
COPY config/chain.yaml /app/config/chain.yaml
COPY LICENSE THIRD_PARTY.md /app/
COPY licenses /app/licenses
COPY packaging/bin/caveman-supervisor packaging/bin/caveman-gateway /app/
ENV HOME=/state CODEX_HOME=/state/codex OPENCODEX_HOME=/state/opencodex \
    CAVEMAN_HOME=/state/caveman CAVEMAN_CCR_DB=/state/caveman/ccr.db \
    CAVEMAN_RECOVERY=mcp CAVEMAN_OFFLINE=1 CAVEMAN_TELEMETRY=0 CAVE_SSRF_ALLOWLIST=127.0.0.1 \
    CAVEMAN_CONFIG=/app/config/chain.yaml CAVE_CONFIG=/app/config/chain.yaml \
    GATEWAY_TLS_CERT=/certs/server.crt GATEWAY_TLS_KEY=/run/secrets/server.key \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt NODE_USE_ENV_PROXY=1 \
    NO_PROXY=localhost,127.0.0.1,::1 no_proxy=localhost,127.0.0.1,::1
ENV PATH="/app/node_modules/.bin:/opt/caveman/bin:${PATH}" CAVEMAN_LISTEN=127.0.0.1:8787 OCX_TELEMETRY=0 DO_NOT_TRACK=1 CODEX_CLIENT_VERSION=0.177.3
LABEL io.caveman.port-layout="mapped-v1"
ENTRYPOINT ["/app/caveman-supervisor"]
