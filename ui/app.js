(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const { getCurrentWindow } = window.__TAURI__.window;
  const { open: openDialog } = window.__TAURI__.dialog;

  const appWindow = getCurrentWindow();

  // ======================== SOUND ENGINE ========================
  const Sound = (() => {
    let uiVolume = 80;
    let lastHover = 0;
    let lastClick = 0;
    let lastType = 0;
    let audioCtx = null;

    const wavs = {
      hover: new Audio("sounds/hover.wav"),
      click: new Audio("sounds/click.wav"),
      type: new Audio("sounds/type.wav"),
    };

    function getCtx() {
      if (!audioCtx) {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        if (Ctx) audioCtx = new Ctx();
      }
      if (audioCtx && audioCtx.state === "suspended") {
        audioCtx.resume().catch(() => {});
      }
      return audioCtx;
    }

    function playWav(key) {
      if (uiVolume <= 0) return;
      const base = wavs[key];
      if (!base) return;
      const clone = base.cloneNode();
      clone.volume = Math.max(0, Math.min(1, uiVolume / 100));
      clone.play().catch(() => {});
    }

    function playSweep(durationMs, startFreq, endFreq, amplitude) {
      if (uiVolume <= 0) return;
      const ctx = getCtx();
      if (!ctx) return;
      const now = ctx.currentTime;
      const dur = durationMs / 1000;
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(startFreq, now);
      osc.frequency.linearRampToValueAtTime(endFreq, now + dur);
      const peak = amplitude * (uiVolume / 100);
      gain.gain.setValueAtTime(0.001, now);
      gain.gain.linearRampToValueAtTime(peak, now + dur * 0.12);
      gain.gain.exponentialRampToValueAtTime(0.001, now + dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now);
      osc.stop(now + dur + 0.02);
    }

    return {
      setVolume(v) {
        uiVolume = Math.max(0, Math.min(100, Math.round(v)));
      },
      playHover() {
        const now = Date.now();
        if (now - lastHover < 45) return;
        lastHover = now;
        playWav("hover");
      },
      playClick() {
        const now = Date.now();
        if (now - lastClick < 80) return;
        lastClick = now;
        playWav("click");
      },
      playType() {
        const now = Date.now();
        if (now - lastType < 25) return;
        lastType = now;
        playWav("type");
      },
      playModalOpen() {
        playSweep(95, 420, 740, 0.22);
      },
      playModalClose() {
        playSweep(90, 680, 380, 0.20);
      },
      playLaunch() {
        if (uiVolume <= 0) return;
        const ctx = getCtx();
        if (!ctx) return;
        const now = ctx.currentTime;
        const dur = 0.22;
        const freqs = [[440, 480], [660, 770], [880, 1060]];
        freqs.forEach(([f0, f1], idx) => {
          const osc = ctx.createOscillator();
          const gain = ctx.createGain();
          osc.type = "sine";
          osc.frequency.setValueAtTime(f0, now);
          osc.frequency.linearRampToValueAtTime(f1, now + dur);
          const peak = (idx === 0 ? 0.15 : 0.11) * (uiVolume / 100);
          gain.gain.setValueAtTime(0.001, now);
          gain.gain.linearRampToValueAtTime(peak, now + 0.025);
          gain.gain.exponentialRampToValueAtTime(0.001, now + dur);
          osc.connect(gain);
          gain.connect(ctx.destination);
          osc.start(now);
          osc.stop(now + dur + 0.02);
        });
      },
      playError() {
        playSweep(70, 210, 195, 0.24);
        setTimeout(() => playSweep(80, 165, 150, 0.24), 85);
      },
    };
  })();

  // Default pixel-art Steve avatar (8x8 SVG data URL)
  const DEFAULT_AVATAR_URL =
    "data:image/svg+xml;utf8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8" shape-rendering="crispEdges">` +
        `<rect width="8" height="8" fill="#C6906B"/>` +
        `<rect x="0" y="0" width="8" height="2" fill="#2B1E16"/>` +
        `<rect x="0" y="2" width="1" height="1" fill="#2B1E16"/>` +
        `<rect x="7" y="2" width="1" height="1" fill="#2B1E16"/>` +
        `<rect x="1" y="4" width="1" height="1" fill="#F8FAFC"/>` +
        `<rect x="2" y="4" width="1" height="1" fill="#38BDF8"/>` +
        `<rect x="5" y="4" width="1" height="1" fill="#38BDF8"/>` +
        `<rect x="6" y="4" width="1" height="1" fill="#F8FAFC"/>` +
        `<rect x="3" y="5" width="2" height="1" fill="#9A6345"/>` +
        `<rect x="2" y="6" width="1" height="1" fill="#B07A57"/>` +
        `<rect x="3" y="6" width="2" height="1" fill="#6B3E2E"/>` +
        `<rect x="5" y="6" width="1" height="1" fill="#B07A57"/>` +
        `<rect x="2" y="7" width="1" height="1" fill="#6B3E2E"/>` +
        `<rect x="3" y="7" width="2" height="1" fill="#B07A57"/>` +
        `<rect x="5" y="7" width="1" height="1" fill="#6B3E2E"/>` +
      `</svg>`
    );

  // ======================== DOM REFS ========================
  const $ = (id) => document.getElementById(id);

  const versionBadgeLabel = $("versionBadgeLabel");
  const serverStatusButton = $("serverStatusButton");
  const discordButton = $("discordButton");
  const settingsTopButton = $("settingsTopButton");
  const minimizeButton = $("minimizeButton");
  const closeButton = $("closeButton");

  const avatarImageView = $("avatarImageView");
  const usernameField = $("usernameField");
  const accountHintLabel = $("accountHintLabel");

  const statusContainer = $("statusContainer");
  const statusLabel = $("statusLabel");
  const progressDetailLabel = $("progressDetailLabel");
  const launchProgressBar = $("launchProgressBar");
  const launchProgressFill = $("launchProgressFill");

  const configureButton = $("configureButton");
  const playButton = $("playButton");

  // Settings modal
  const settingsModalBackdrop = $("settingsModalBackdrop");
  const settingsModalCard = $("settingsModalCard");
  const closeModalTopBtn = $("closeModalTopBtn");
  const tabPerformanceBtn = $("tabPerformanceBtn");
  const tabDisplayBtn = $("tabDisplayBtn");
  const tabGeneralBtn = $("tabGeneralBtn");
  const performancePane = $("performancePane");
  const displayPane = $("displayPane");
  const generalPane = $("generalPane");

  const ramSlider = $("ramSlider");
  const ramSliderTicks = $("ramSliderTicks");
  const ramQualityBadge = $("ramQualityBadge");
  const ramValueLabel = $("ramValueLabel");
  const ramSystemHintLabel = $("ramSystemHintLabel");
  const ramPresetBtns = {
    2048: $("ramPreset2Btn"),
    4096: $("ramPreset4Btn"),
    6144: $("ramPreset6Btn"),
    8192: $("ramPreset8Btn"),
    12288: $("ramPreset12Btn"),
  };
  const optimizeJvmCheck = $("optimizeJvmCheck");

  const resWidthField = $("resWidthField");
  const resHeightField = $("resHeightField");
  const aspectRatioBadge = $("aspectRatioBadge");
  const detectMonitorBtn = $("detectMonitorBtn");
  const resPresetBtns = [
    [854, 480, $("preset480Btn")],
    [1280, 720, $("preset720Btn")],
    [1600, 900, $("preset900Btn")],
    [1920, 1080, $("preset1080Btn")],
    [2560, 1440, $("preset1440Btn")],
  ];
  const fullscreenCheck = $("fullscreenCheck");

  const instanceDirField = $("instanceDirField");
  const browseBtn = $("browseBtn");
  const openFolderBtn = $("openFolderBtn");
  const volumeSlider = $("volumeSlider");
  const muteToggleBtn = $("muteToggleBtn");
  const volumeValueLabel = $("volumeValueLabel");
  const closeOnLaunchCheck = $("closeOnLaunchCheck");
  const verifyModpackBtn = $("verifyModpackBtn");

  const validationErrorLabel = $("validationErrorLabel");
  const resetBtn = $("resetBtn");
  const cancelBtn = $("cancelBtn");
  const saveBtn = $("saveBtn");

  // Java modal
  const javaInstallBackdrop = $("javaInstallBackdrop");
  const javaInstallStatusLabel = $("javaInstallStatusLabel");
  const javaInstallProgressFill = $("javaInstallProgressFill");

  // Crash modal
  const crashBackdrop = $("crashBackdrop");
  const crashCard = $("crashCard");
  const crashCloseXBtn = $("crashCloseXBtn");
  const crashMessageLabel = $("crashMessageLabel");
  const crashConfigBtn = $("crashConfigBtn");
  const crashRetryBtn = $("crashRetryBtn");

  // Password modal
  const passwordBackdrop = $("passwordBackdrop");
  const passwordCard = $("passwordCard");
  const playPasswordField = $("playPasswordField");
  const passwordErrorLabel = $("passwordErrorLabel");
  const passwordCancelBtn = $("passwordCancelBtn");
  const passwordContinueBtn = $("passwordContinueBtn");

  // ======================== STATE ========================
  let config = null;
  let workingConfig = null;
  let memInfo = { totalMb: 8192, safeMaxMb: 6144, recommendedMb: 4096 };
  let launching = false;
  let gameRunning = false;
  let playPasswordVerified = false;
  let initialVolumeBeforeOpen = 80;
  let volumeBeforeMute = 80;
  let validationTimer = null;
  let skinDebounceTimer = null;
  let settingsOpen = false;

  // ======================== HELPERS ========================
  const USERNAME_RE = /^[A-Za-z0-9_]{3,16}$/;

  function formatCleanVersion(raw, fallback = "1.0.3") {
    if (!raw || !raw.trim()) return fallback;
    let c = raw.trim().replace("-EVENTO", "");
    if (c.startsWith("v") || c.startsWith("V")) c = c.slice(1).trim();
    return c || fallback;
  }

  function gcd(a, b) {
    return b === 0 ? a : gcd(b, a % b);
  }

  function bindButtonSounds(btn) {
    if (!btn) return;
    btn.addEventListener("mouseenter", () => Sound.playHover());
    btn.addEventListener("click", () => Sound.playClick());
  }

  function updateSliderTrack(slider) {
    const min = parseFloat(slider.min);
    const max = parseFloat(slider.max);
    const val = parseFloat(slider.value);
    const pct = Math.max(0, Math.min(100, ((val - min) / Math.max(0.0001, max - min)) * 100));
    slider.style.background = `linear-gradient(to right, #38BDF8 0%, #38BDF8 ${pct}%, #1E293B ${pct}%, #1E293B 100%)`;
  }

  function showModal(backdrop) {
    backdrop.classList.remove("hidden");
  }

  function hideModal(backdrop) {
    backdrop.classList.add("hidden");
  }

  function refreshConfigIndicators() {
    if (!config) return;
    const clean = formatCleanVersion(config.installedModpackVersion, "1.0.3");
    versionBadgeLabel.textContent = `v${clean} · 1.21.4`;
  }

  function updateAccountHint(raw) {
    const t = (raw || "").trim();
    if (!t) {
      accountHintLabel.textContent = "Perfil del evento · Acceso rápido";
    } else if (USERNAME_RE.test(t)) {
      accountHintLabel.textContent = `Listo para jugar como ${t}`;
    } else {
      accountHintLabel.textContent = "Usa 3–16 letras, números o guion bajo";
    }
  }

  function updateSkinAvatar(raw) {
    const expected = (raw || "").trim();
    if (!expected || !USERNAME_RE.test(expected)) {
      avatarImageView.src = DEFAULT_AVATAR_URL;
      return;
    }
    invoke("fetch_skin_avatar", { username: expected }).then((dataUrl) => {
      const current = (usernameField.value || "").trim();
      if (current === expected) {
        avatarImageView.src = dataUrl || DEFAULT_AVATAR_URL;
      }
    });
  }

  function persistUsernameSilently() {
    if (!config) return;
    const candidate = (usernameField.value || "").trim();
    if (USERNAME_RE.test(candidate) && candidate !== config.username) {
      config.username = candidate;
      invoke("save_launcher_config", { cfg: config }).catch(() => {});
    }
  }

  function setBusyState(busy, playText) {
    launching = busy;
    playButton.disabled = busy || gameRunning;
    if (playText !== null && playText !== undefined) {
      playButton.textContent = playText;
    }
    configureButton.disabled = busy;
    usernameField.disabled = busy;
    if (validationTimer) {
      clearTimeout(validationTimer);
      validationTimer = null;
    }
    statusContainer.style.visibility = busy ? "visible" : "hidden";
    launchProgressBar.style.display = busy ? "block" : "none";
    progressDetailLabel.style.display = busy ? "inline-block" : "none";
    if (!busy) {
      launchProgressFill.style.width = "0%";
      launchProgressFill.classList.remove("indeterminate");
      progressDetailLabel.textContent = "";
    }
  }

  function showStatusMessage(msg, isError) {
    statusLabel.classList.toggle("status-label-error", !!isError);
    statusLabel.textContent = msg;
    statusContainer.style.visibility = "visible";
  }

  function showTransientNotice(msg, isError) {
    if (validationTimer) clearTimeout(validationTimer);
    launchProgressBar.style.display = "none";
    progressDetailLabel.style.display = "none";
    showStatusMessage(msg, isError);
    validationTimer = setTimeout(() => {
      if (!launching) {
        statusContainer.style.visibility = "hidden";
      }
    }, 3500);
  }

  async function refreshServerStatus() {
    const addr = (config && config.serverAddress) || "104.224.55.87:25565";
    try {
      const status = await invoke("ping_mc_server", { address: addr });
      serverStatusButton.classList.remove("server-status-online", "server-status-offline");
      if (status.online) {
        serverStatusButton.textContent = `● ${status.label}`;
        serverStatusButton.classList.add("server-status-online");
      } else {
        serverStatusButton.textContent = `● ${status.label}`;
        serverStatusButton.classList.add("server-status-offline");
      }
    } catch {
      serverStatusButton.classList.remove("server-status-online");
      serverStatusButton.classList.add("server-status-offline");
      serverStatusButton.textContent = "● OFFLINE / EN ESPERA";
    }
  }

  // ======================== SETTINGS MODAL ========================
  function selectTab(idx) {
    const tabs = [
      [tabPerformanceBtn, performancePane],
      [tabDisplayBtn, displayPane],
      [tabGeneralBtn, generalPane],
    ];
    tabs.forEach(([btn, pane], i) => {
      btn.classList.toggle("settings-tab-btn-active", i === idx);
      pane.classList.toggle("hidden-pane", i !== idx);
    });
    if (idx === 0) updateSliderTrack(ramSlider);
    if (idx === 2) updateSliderTrack(volumeSlider);
  }

  function showSettingsError(msg) {
    validationErrorLabel.textContent = msg;
    validationErrorLabel.classList.remove("hidden-pane");
  }

  function clearSettingsError() {
    validationErrorLabel.classList.add("hidden-pane");
  }

  function updateRamUI(gbVal) {
    const snappedGb = Math.round(gbVal * 2) / 2;
    const mb = Math.round(snappedGb * 1024);
    ramValueLabel.textContent = `${snappedGb.toFixed(1)} GB · ${mb} MB`;

    Object.entries(ramPresetBtns).forEach(([val, btn]) => {
      btn.classList.toggle("btn-preset-chip-active", parseInt(val, 10) === mb);
    });

    const absCeil = Math.max(2048, memInfo.totalMb - 1024);
    ramPresetBtns[6144].disabled = 6144 > absCeil;
    ramPresetBtns[8192].disabled = 8192 > absCeil;
    ramPresetBtns[12288].disabled = 12288 > absCeil;

    ramQualityBadge.classList.remove("status-chip-good", "status-chip-warn");
    if (mb > memInfo.safeMaxMb) {
      ramQualityBadge.textContent = "ALTO";
      ramQualityBadge.classList.add("status-chip-warn");
    } else if (mb >= 4096) {
      ramQualityBadge.textContent = "ÓPTIMO";
      ramQualityBadge.classList.add("status-chip-good");
    } else {
      ramQualityBadge.textContent = "LIGERO";
      ramQualityBadge.classList.add("status-chip-good");
    }

    const sysGb = memInfo.totalMb / 1024;
    const safeGb = memInfo.safeMaxMb / 1024;
    if (mb > memInfo.safeMaxMb) {
      ramSystemHintLabel.classList.add("ram-hint-warning");
      ramSystemHintLabel.textContent = `⚠ Excede lo recomendado (RAM total: ${sysGb.toFixed(1)} GB · máximo seguro: ${safeGb.toFixed(1)} GB)`;
    } else {
      ramSystemHintLabel.classList.remove("ram-hint-warning");
      ramSystemHintLabel.textContent = `RAM detectada: ${sysGb.toFixed(1)} GB · Máximo seguro recomendado: ${safeGb.toFixed(1)} GB`;
    }
    updateSliderTrack(ramSlider);
  }

  function updateVolumeUI(vol) {
    const v = Math.max(0, Math.min(100, Math.round(vol)));
    if (v > 0) volumeBeforeMute = v;
    volumeValueLabel.textContent = v <= 0 ? "0% (Silencio)" : `${v}%`;
    muteToggleBtn.textContent = v <= 0 ? "Activar audio" : "Silenciar";
    Sound.setVolume(v);
    updateSliderTrack(volumeSlider);
  }

  function updateDisplayMeta() {
    const wStr = resWidthField.value.trim();
    const hStr = resHeightField.value.trim();
    resPresetBtns.forEach(([pw, ph, btn]) => {
      btn.classList.toggle("btn-preset-chip-active", String(pw) === wStr && String(ph) === hStr);
    });
    const w = parseInt(wStr, 10);
    const h = parseInt(hStr, 10);
    if (w > 0 && h > 0) {
      const g = gcd(w, h);
      const tier = w >= 2560 ? " · QHD" : w >= 1920 ? " · FHD" : w >= 1280 ? " · HD" : "";
      aspectRatioBadge.textContent = `${w / g}:${h / g}${tier}`;
    } else {
      aspectRatioBadge.textContent = "Personalizada";
    }
  }

  function updateResDisabled(fs) {
    resWidthField.disabled = fs;
    resHeightField.disabled = fs;
    detectMonitorBtn.disabled = fs;
    resPresetBtns.forEach(([, , btn]) => (btn.disabled = fs));
  }

  function loadFieldsFromConfig(cfg) {
    const maxGb = Math.max(4, Math.min(16, Math.ceil(memInfo.totalMb / 1024)));
    ramSlider.min = "2";
    ramSlider.max = String(maxGb);
    ramSliderTicks.innerHTML = "";
    for (let t = 2; t <= maxGb; t += 2) {
      const span = document.createElement("span");
      span.textContent = `${t}`;
      ramSliderTicks.appendChild(span);
    }
    const snappedGb = Math.round((cfg.ramMb / 1024) * 2) / 2;
    ramSlider.value = String(Math.max(2, Math.min(maxGb, snappedGb)));
    updateRamUI(parseFloat(ramSlider.value));
    optimizeJvmCheck.checked = cfg.optimizeJvm !== false;

    resWidthField.value = String(cfg.resolutionWidth);
    resHeightField.value = String(cfg.resolutionHeight);
    fullscreenCheck.checked = !!cfg.fullscreen;
    updateResDisabled(!!cfg.fullscreen);
    updateDisplayMeta();

    instanceDirField.value = cfg.instanceDirectory || "";
    const vol = cfg.uiVolume ?? 80;
    volumeSlider.value = String(vol);
    updateVolumeUI(vol);
    closeOnLaunchCheck.checked = !!cfg.closeOnLaunch;
  }

  function openSettingsModal() {
    if (launching) return;
    persistUsernameSilently();
    Sound.playModalOpen();
    workingConfig = { ...config };
    initialVolumeBeforeOpen = config.uiVolume ?? 80;
    volumeBeforeMute = initialVolumeBeforeOpen > 0 ? initialVolumeBeforeOpen : 80;
    settingsOpen = true;
    selectTab(0);
    loadFieldsFromConfig(workingConfig);
    clearSettingsError();
    showModal(settingsModalBackdrop);
  }

  function closeSettingsModal() {
    settingsOpen = false;
    Sound.setVolume(initialVolumeBeforeOpen);
    Sound.playModalClose();
    hideModal(settingsModalBackdrop);
  }

  // ======================== PASSWORD MODAL ========================
  function openPasswordModal() {
    Sound.playModalOpen();
    playPasswordField.value = "";
    passwordErrorLabel.textContent = "";
    passwordErrorLabel.classList.add("hidden-pane");
    showModal(passwordBackdrop);
    setTimeout(() => playPasswordField.focus(), 80);
  }

  async function confirmPassword() {
    const ok = await invoke("verify_play_password", { password: playPasswordField.value || "" });
    if (!ok) {
      Sound.playError();
      passwordErrorLabel.textContent = "Contraseña incorrecta. No puedes jugar sin la clave correcta.";
      passwordErrorLabel.classList.remove("hidden-pane");
      playPasswordField.focus();
      playPasswordField.select();
      return;
    }
    playPasswordVerified = true;
    hideModal(passwordBackdrop);
    setTimeout(proceedWithLaunch, 180);
  }

  // ======================== LAUNCH & VERIFY ========================
  async function onPlayClick() {
    if (launching || gameRunning) return;
    const username = (usernameField.value || "").trim();
    if (!username || !USERNAME_RE.test(username)) {
      Sound.playError();
      usernameField.classList.add("username-input-error");
      showTransientNotice(
        !username
          ? "Debes ingresar tu nombre antes de jugar."
          : "Nombre inválido: usa 3–16 letras, números o _",
        true
      );
      usernameField.focus();
      return;
    }
    usernameField.classList.remove("username-input-error");
    if (!playPasswordVerified) {
      openPasswordModal();
      return;
    }
    proceedWithLaunch();
  }

  async function proceedWithLaunch() {
    if (!playPasswordVerified || launching || gameRunning) return;
    const username = (usernameField.value || "").trim();
    if (!USERNAME_RE.test(username)) return;

    Sound.playLaunch();
    config.username = username;
    await invoke("save_launcher_config", { cfg: config }).catch(() => {});

    setBusyState(true, "PREPARANDO...");
    launchProgressFill.style.width = "2%";
    progressDetailLabel.textContent = "2%";
    showStatusMessage("Verificando entorno Java 21...", false);

    try {
      const hasJava = await invoke("check_java_installed", {
        instanceDir: config.instanceDirectory,
      });

      if (!hasJava) {
        javaInstallStatusLabel.textContent = "Descargando Java 21 Portable... 0%";
        javaInstallProgressFill.style.width = "0%";
        javaInstallProgressFill.classList.remove("indeterminate");
        showModal(javaInstallBackdrop);
        try {
          await invoke("ensure_java_runtime", { instanceDir: config.instanceDirectory });
        } finally {
          hideModal(javaInstallBackdrop);
        }
      }

      launchProgressFill.style.width = "8%";
      progressDetailLabel.textContent = "8%";
      showStatusMessage("Sincronizando modpack...", false);

      const outcome = await invoke("sync_and_launch", { cfg: config });
      config.installedModpackVersion = outcome.modpackVersion;
      refreshConfigIndicators();
      launchProgressFill.style.width = "100%";
      progressDetailLabel.textContent = "100%";

      if (outcome.processStarted) {
        gameRunning = true;
        showTransientNotice(outcome.statusMessage, false);
        setBusyState(false, "EN EJECUCIÓN");
        playButton.disabled = true;
      } else {
        Sound.playError();
        setBusyState(false, "JUGAR");
        showTransientNotice(outcome.statusMessage, true);
      }
    } catch (err) {
      Sound.playError();
      setBusyState(false, "JUGAR");
      showTransientNotice(`Error al iniciar: ${err}`, true);
    }
  }

  async function verifyModpackIntegrityOnly() {
    if (launching || gameRunning) return;
    setBusyState(true, "VERIFICANDO...");
    launchProgressFill.style.width = "5%";
    progressDetailLabel.textContent = "5%";
    showStatusMessage("Comprobando integridad de archivos...", false);

    try {
      const res = await invoke("verify_modpack_only", { cfg: config });
      const [ver, count] = String(res).split("|");
      config.installedModpackVersion = ver || config.installedModpackVersion;
      refreshConfigIndicators();
      setBusyState(false, "JUGAR");
      showTransientNotice(`Archivos verificados correctamente (${count || 0} intactos).`, false);
    } catch (err) {
      Sound.playError();
      setBusyState(false, "JUGAR");
      showTransientNotice(`Error al verificar: ${err}`, true);
    }
  }

  // ======================== INIT & LISTENERS ========================
  async function init() {
    avatarImageView.src = DEFAULT_AVATAR_URL;

    // Bind sounds
    [
      serverStatusButton, discordButton, settingsTopButton, minimizeButton, closeButton,
      configureButton, playButton, closeModalTopBtn, tabPerformanceBtn, tabDisplayBtn,
      tabGeneralBtn, ...Object.values(ramPresetBtns), detectMonitorBtn, browseBtn,
      openFolderBtn, muteToggleBtn, verifyModpackBtn, ...resPresetBtns.map((r) => r[2]),
      resetBtn, cancelBtn, saveBtn, crashCloseXBtn, crashConfigBtn, crashRetryBtn,
      passwordCancelBtn, passwordContinueBtn,
    ].forEach(bindButtonSounds);

    // Window controls
    minimizeButton.addEventListener("click", () => appWindow.minimize());
    closeButton.addEventListener("click", () => {
      persistUsernameSilently();
      appWindow.close();
    });
    discordButton.addEventListener("click", () => invoke("open_discord").catch(() => {}));
    serverStatusButton.addEventListener("click", () => {
      serverStatusButton.textContent = "● SERVIDOR · Ping...";
      refreshServerStatus();
    });

    // Username input
    usernameField.addEventListener("input", () => {
      usernameField.classList.remove("username-input-error");
      updateAccountHint(usernameField.value);
      if (skinDebounceTimer) clearTimeout(skinDebounceTimer);
      const val = (usernameField.value || "").trim();
      if (!val) {
        avatarImageView.src = DEFAULT_AVATAR_URL;
      } else {
        skinDebounceTimer = setTimeout(() => updateSkinAvatar(val), 250);
      }
    });
    usernameField.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        Sound.playClick();
        onPlayClick();
      } else if (e.key.length === 1 || e.key === "Backspace") {
        Sound.playType();
      }
    });
    usernameField.addEventListener("blur", persistUsernameSilently);

    // Main actions
    settingsTopButton.addEventListener("click", openSettingsModal);
    configureButton.addEventListener("click", openSettingsModal);
    playButton.addEventListener("click", onPlayClick);

    // Settings modal events
    closeModalTopBtn.addEventListener("click", closeSettingsModal);
    cancelBtn.addEventListener("click", closeSettingsModal);
    settingsModalBackdrop.addEventListener("click", (e) => {
      if (e.target === settingsModalBackdrop) closeSettingsModal();
    });
    settingsModalCard.addEventListener("click", (e) => e.stopPropagation());

    tabPerformanceBtn.addEventListener("click", () => selectTab(0));
    tabDisplayBtn.addEventListener("click", () => selectTab(1));
    tabGeneralBtn.addEventListener("click", () => selectTab(2));

    ramSlider.addEventListener("input", () => updateRamUI(parseFloat(ramSlider.value)));
    Object.entries(ramPresetBtns).forEach(([mb, btn]) => {
      btn.addEventListener("click", () => {
        const target = Math.min(parseFloat(ramSlider.max), parseInt(mb, 10) / 1024);
        ramSlider.value = String(target);
        updateRamUI(target);
      });
    });

    resWidthField.addEventListener("input", updateDisplayMeta);
    resHeightField.addEventListener("input", updateDisplayMeta);
    fullscreenCheck.addEventListener("change", () => updateResDisabled(fullscreenCheck.checked));
    resPresetBtns.forEach(([w, h, btn]) => {
      btn.addEventListener("click", () => {
        resWidthField.value = String(w);
        resHeightField.value = String(h);
        clearSettingsError();
        updateDisplayMeta();
      });
    });
    detectMonitorBtn.addEventListener("click", () => {
      const w = Math.max(854, Math.round(window.screen.width * (window.devicePixelRatio || 1)));
      const h = Math.max(480, Math.round(window.screen.height * (window.devicePixelRatio || 1)));
      resWidthField.value = String(w);
      resHeightField.value = String(h);
      clearSettingsError();
      updateDisplayMeta();
    });

    browseBtn.addEventListener("click", async () => {
      try {
        const selected = await openDialog({
          directory: true,
          multiple: false,
          title: "Seleccionar carpeta de instancia Minecraft",
          defaultPath: instanceDirField.value || undefined,
        });
        if (selected && typeof selected === "string") {
          instanceDirField.value = selected;
        }
      } catch {}
    });

    openFolderBtn.addEventListener("click", async () => {
      try {
        await invoke("open_folder", { path: instanceDirField.value || config.instanceDirectory });
        clearSettingsError();
      } catch (err) {
        Sound.playError();
        showSettingsError(String(err));
      }
    });

    volumeSlider.addEventListener("input", () => updateVolumeUI(parseInt(volumeSlider.value, 10)));
    volumeSlider.addEventListener("change", () => Sound.playClick());
    muteToggleBtn.addEventListener("click", () => {
      const cur = parseInt(volumeSlider.value, 10);
      const next = cur > 0 ? 0 : Math.max(20, volumeBeforeMute);
      volumeSlider.value = String(next);
      updateVolumeUI(next);
    });

    verifyModpackBtn.addEventListener("click", () => {
      settingsOpen = false;
      hideModal(settingsModalBackdrop);
      setTimeout(verifyModpackIntegrityOnly, 180);
    });

    resetBtn.addEventListener("click", async () => {
      const defaults = await invoke("get_default_config");
      loadFieldsFromConfig(defaults);
      clearSettingsError();
    });

    saveBtn.addEventListener("click", async () => {
      const w = parseInt(resWidthField.value.trim(), 10);
      const h = parseInt(resHeightField.value.trim(), 10);
      if (Number.isNaN(w) || Number.isNaN(h)) {
        Sound.playError();
        selectTab(1);
        showSettingsError("La resolución debe ser numérica (ej. 1280 × 720).");
        return;
      }
      if (w < 640 || h < 480) {
        Sound.playError();
        selectTab(1);
        showSettingsError("La resolución mínima permitida es 640 × 480.");
        return;
      }
      const dirText = instanceDirField.value.trim();
      if (!dirText) {
        Sound.playError();
        selectTab(2);
        showSettingsError("Debes indicar una carpeta de instancia válida.");
        return;
      }
      const snappedGb = Math.round(parseFloat(ramSlider.value) * 2) / 2;
      const ramMb = Math.round(snappedGb * 1024);
      const absCeil = Math.max(2048, memInfo.totalMb - 1024);
      if (ramMb > absCeil) {
        Sound.playError();
        selectTab(0);
        showSettingsError(
          `La RAM asignada (${ramMb} MB) supera el límite seguro para tu PC. Reduce a ${(memInfo.safeMaxMb / 1024).toFixed(1)} GB o menos.`
        );
        return;
      }

      const updated = {
        ...workingConfig,
        username: (usernameField.value || "").trim(),
        ramMb,
        optimizeJvm: optimizeJvmCheck.checked,
        instanceDirectory: dirText,
        resolutionWidth: w,
        resolutionHeight: h,
        fullscreen: fullscreenCheck.checked,
        uiVolume: parseInt(volumeSlider.value, 10),
        closeOnLaunch: closeOnLaunchCheck.checked,
      };
      config = updated;
      Sound.setVolume(config.uiVolume);
      refreshConfigIndicators();
      await invoke("save_launcher_config", { cfg: config }).catch(() => {});
      settingsOpen = false;
      hideModal(settingsModalBackdrop);
      showTransientNotice("Configuración guardada correctamente.", false);
    });

    // Crash modal
    const closeCrash = () => {
      Sound.playModalClose();
      hideModal(crashBackdrop);
    };
    crashCloseXBtn.addEventListener("click", closeCrash);
    crashBackdrop.addEventListener("click", (e) => {
      if (e.target === crashBackdrop) closeCrash();
    });
    crashCard.addEventListener("click", (e) => e.stopPropagation());
    crashConfigBtn.addEventListener("click", () => {
      hideModal(crashBackdrop);
      setTimeout(openSettingsModal, 180);
    });
    crashRetryBtn.addEventListener("click", () => {
      hideModal(crashBackdrop);
      setTimeout(onPlayClick, 180);
    });

    // Password modal
    passwordCancelBtn.addEventListener("click", () => {
      Sound.playModalClose();
      hideModal(passwordBackdrop);
    });
    passwordContinueBtn.addEventListener("click", confirmPassword);
    playPasswordField.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        Sound.playClick();
        confirmPassword();
      } else if (e.key.length === 1 || e.key === "Backspace") {
        Sound.playType();
      }
    });
    passwordCard.addEventListener("click", (e) => e.stopPropagation());

    // ESC closes modals
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        if (!crashBackdrop.classList.contains("hidden")) {
          closeCrash();
        } else if (settingsOpen) {
          closeSettingsModal();
        } else if (!passwordBackdrop.classList.contains("hidden")) {
          Sound.playModalClose();
          hideModal(passwordBackdrop);
        }
      }
    });

    // Backend events
    await listen("launcher://progress", ({ payload }) => {
      if (payload.scope === "java") {
        javaInstallStatusLabel.textContent = payload.message;
        if (payload.progress < 0) {
          javaInstallProgressFill.classList.add("indeterminate");
        } else {
          javaInstallProgressFill.classList.remove("indeterminate");
          javaInstallProgressFill.style.width = `${Math.round(payload.progress * 100)}%`;
        }
      } else {
        const pct = Math.max(0, Math.min(100, Math.round(payload.progress * 100)));
        launchProgressFill.classList.remove("indeterminate");
        launchProgressFill.style.width = `${pct}%`;
        progressDetailLabel.textContent = `${pct}%`;
        showStatusMessage(payload.message, false);
      }
    });

    await listen("launcher://game-crash", ({ payload }) => {
      Sound.playError();
      gameRunning = false;
      setBusyState(false, "JUGAR");
      crashMessageLabel.textContent =
        payload || "Minecraft se cerró inesperadamente al iniciar. Intenta verificar los archivos del modpack desde Configuración.";
      showModal(crashBackdrop);
    });

    await listen("launcher://game-exit", () => {
      gameRunning = false;
      if (!launching) {
        playButton.textContent = "JUGAR";
        playButton.disabled = false;
        configureButton.disabled = false;
      }
      showTransientNotice("Sesión de Minecraft finalizada.", false);
    });

    // Load config + system memory
    try {
      [config, memInfo] = await Promise.all([
        invoke("load_launcher_config"),
        invoke("get_system_memory"),
      ]);
    } catch {
      config = {
        username: "",
        ramMb: 4096,
        instanceDirectory: "",
        resolutionWidth: 1280,
        resolutionHeight: 720,
        uiVolume: 80,
        closeOnLaunch: false,
        fullscreen: false,
        optimizeJvm: true,
        serverAddress: "104.224.55.87:25565",
        installedModpackVersion: "1.0.3-EVENTO",
      };
    }

    Sound.setVolume(config.uiVolume ?? 80);
    refreshConfigIndicators();

    if (config.username && config.username !== "Jugador") {
      usernameField.value = config.username;
    }
    updateAccountHint(usernameField.value);
    updateSkinAvatar(usernameField.value);

    // Fetch latest GitHub tag & ping server
    invoke("fetch_latest_release_version").then((tag) => {
      if (tag) {
        versionBadgeLabel.textContent = `v${tag} · 1.21.4`;
        config.installedModpackVersion = tag;
      }
    });

    refreshServerStatus();
    setInterval(refreshServerStatus, 45000);
  }

  document.addEventListener("DOMContentLoaded", init);
})();
