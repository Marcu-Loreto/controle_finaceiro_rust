# Instalador do Casa em Dia para Windows com Docker Desktop.
#   instalar.ps1              instala ou atualiza (rodar de novo não apaga dados nem senhas)
#   instalar.ps1 whatsapp     cria a instância na Evolution e liga o webhook
#   instalar.ps1 backup       salva uma cópia do banco em backups\
#   instalar.ps1 senha EMAIL  gera um link de nova senha
param([string]$Comando = "instalar", [string]$Email = "")

$root = $PSScriptRoot
$app = Join-Path $root "artifacts\web"
$envFile = Join-Path $app ".env"

function Say($t) { Write-Host "`n== $t" -ForegroundColor Green }
function Die($t) { Write-Host "ERRO: $t" -ForegroundColor Red; exit 1 }
function NewSecret {
    $b = New-Object byte[] 32
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b)
    return ([System.BitConverter]::ToString($b) -replace "-", "").ToLower()
}
function EnvGet($k) {
    foreach ($l in [System.IO.File]::ReadAllLines($envFile)) {
        if ($l.StartsWith("$k=")) { return $l.Substring($k.Length + 1) }
    }
    return ""
}
function Compose {
    & docker compose -f compose.yaml -f compose.home.yaml @args
    if ($LASTEXITCODE -ne 0) { Pop-Location; Die "o Docker Compose falhou (veja a mensagem acima)." }
}
function NeedDocker {
    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) { Die "Docker não encontrado. Instale o Docker Desktop." }
    docker info --format "{{.ServerVersion}}" | Out-Null
    if ($LASTEXITCODE -ne 0) { Die "abra o Docker Desktop, espere ele iniciar e rode de novo." }
}
function NeedInstalled {
    if (-not (Test-Path $envFile)) { Die "o Casa em Dia ainda não foi instalado. Rode o instalar.ps1 primeiro." }
    NeedDocker
}

if (-not (Test-Path (Join-Path $app "compose.home.yaml"))) {
    Die "rode este arquivo de dentro da pasta casa-em-dia (extraída do pacote)."
}

switch ($Comando) {
    { $_ -in "instalar", "atualizar" } {
        NeedDocker
        $mem = [double](docker info --format "{{.MemTotal}}")
        Say ("Memória disponível para o Docker: {0:N1} GB" -f ($mem / 1GB))
        if ($mem -lt 3.3GB) { Write-Host "AVISO: menos de 4 GB para o Docker. A construção pode falhar." -ForegroundColor Yellow }
        if (-not (Test-Path $envFile)) {
            Say "Gerando senhas em $envFile (não compartilhe este arquivo)"
            $linhas = @(
                "SITE_ADDRESS=desativado",
                "APP_BASE_URL=http://localhost:8080",
                "SESSION_SECRET=$(NewSecret)",
                "POSTGRES_PASSWORD=$(NewSecret)",
                "EVOLUTION_DB_PASSWORD=$(NewSecret)",
                "EVOLUTION_API_KEY=$(NewSecret)",
                "EVOLUTION_INSTANCE=casa",
                "WEBHOOK_SECRET=$(NewSecret)"
            )
            [System.IO.File]::WriteAllLines($envFile, $linhas, (New-Object System.Text.UTF8Encoding $false))
        }
        Push-Location $app
        $jobs = 2
        if ($mem -lt 7GB) { $jobs = 1 }
        Say "Construindo (na primeira vez demora bastante; não desligue)"
        Compose build --build-arg "CARGO_BUILD_JOBS=$jobs" app
        Say "Iniciando"
        Compose up -d
        Compose ps
        Pop-Location
        Say "Pronto"
        Write-Host "Abra no navegador deste PC: http://localhost:8080"
        Write-Host "Próximo passo (número dedicado): powershell -ExecutionPolicy Bypass -File `"$PSCommandPath`" whatsapp"
    }
    "whatsapp" {
        NeedInstalled
        $key = EnvGet "EVOLUTION_API_KEY"
        $instance = EnvGet "EVOLUTION_INSTANCE"
        if (-not $instance) { $instance = "casa" }
        Say "Criando a instância '$instance' na Evolution"
        foreach ($i in 1..30) {
            try { Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 "http://127.0.0.1:8081/" | Out-Null; break }
            catch { Start-Sleep -Seconds 2 }
        }
        $body = @{ instanceName = $instance; integration = "WHATSAPP-BAILEYS"; qrcode = $true } | ConvertTo-Json
        try {
            Invoke-WebRequest -UseBasicParsing -Method Post -Uri "http://127.0.0.1:8081/instance/create" `
                -Headers @{ apikey = $key } -ContentType "application/json" -Body $body | Out-Null
            Write-Host "Instância criada."
        }
        catch {
            $code = 0
            if ($_.Exception.Response) { $code = [int]$_.Exception.Response.StatusCode }
            if ($code -ne 403 -and $code -ne 409) { Die "a Evolution não criou a instância (resposta $code). $($_.Exception.Message)" }
            Write-Host "A instância provavelmente já existe (resposta $code); seguindo."
        }
        Push-Location $app
        Compose exec -T app casa-web set-webhook http://app:8080/webhooks/evolution
        Pop-Location
        Write-Host ""
        Write-Host "Falta ler o QR code:"
        Write-Host "  1. Abra http://127.0.0.1:8081/manager"
        Write-Host "  2. Entre com a chave EVOLUTION_API_KEY, que está em $envFile"
        Write-Host "  3. Abra a instância '$instance' e mostre o QR code."
        Write-Host "  4. No celular do número dedicado: WhatsApp > Aparelhos conectados > Conectar um aparelho."
    }
    "backup" {
        NeedInstalled
        $dir = Join-Path $root "backups"
        New-Item -ItemType Directory -Force $dir | Out-Null
        $nome = "casa-{0}.dump" -f (Get-Date -Format "yyyyMMdd-HHmmss")
        # O arquivo é gerado dentro do contêiner e copiado: o PowerShell corromperia dados binários.
        Push-Location $app
        Compose exec -T postgres pg_dump -U casa -Fc --no-owner -f /tmp/casa.dump casa
        Compose cp postgres:/tmp/casa.dump (Join-Path $dir $nome)
        Compose exec -T postgres rm /tmp/casa.dump
        Pop-Location
        Write-Host "Backup gravado em $(Join-Path $dir $nome). Copie também para outro aparelho."
    }
    "senha" {
        NeedInstalled
        if (-not $Email) { Die "informe o e-mail: instalar.ps1 senha pessoa@exemplo.com" }
        Push-Location $app
        Compose exec -T app casa-web reset-password-link $Email
        Pop-Location
    }
    default { Die "comando desconhecido. Use: instalar, whatsapp, backup ou senha EMAIL." }
}
