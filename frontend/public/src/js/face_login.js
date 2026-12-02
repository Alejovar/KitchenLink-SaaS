const escFaceLogin = window.KL.esc;
/** Login facial con descriptor enviado al servidor y PIN. */

(function () {
  'use strict';

  // ──────────────────────────────────────────────
  // CONFIGURACIÓN
  // ──────────────────────────────────────────────
  const MODEL_PATH   = '/src/face-models';
    const SCAN_INTERVAL= 1500;   // ms entre detecciones
  const STABLE_HITS  = 2;      // Detecciones consecutivas requeridas antes de autenticar

  // Elementos del DOM
  const faceArea     = document.getElementById('faceLoginArea');
  const manualArea   = document.getElementById('manualLoginArea');
  const video        = document.getElementById('faceLoginVideo');
  const canvas       = document.getElementById('faceLoginCanvas');
  const statusEl     = document.getElementById('faceLoginStatus');
  const faceError    = document.getElementById('faceLoginError');
  const btnToPass    = document.getElementById('btnSwitchToPassword');
  const btnToFace    = document.getElementById('btnSwitchToFace');

  // Estado
  let scanInterval  = null;
  let isAuthenticating = false;

  // ──────────────────────────────────────────────
  // SWITCH MODO
  // ──────────────────────────────────────────────
  function showManual() {
    faceArea.style.display  = 'none';
    manualArea.style.display = 'flex';
    manualArea.style.flexDirection = 'column';
    stopCamera();
  }

  function showFacial() {
    manualArea.style.display = 'none';
    faceArea.style.display   = 'flex';
    startCamera();
  }

  if (btnToPass) btnToPass.addEventListener('click', showManual);
  if (btnToFace) btnToFace.addEventListener('click', showFacial);

  // ──────────────────────────────────────────────
  // HELPERS DE STATUS
  // ──────────────────────────────────────────────
  function setStatus(icon, text, cls = '') {
    statusEl.innerHTML = `<i class="fas fa-${escFaceLogin(icon)}"></i><span>${escFaceLogin(text)}</span>`;
    statusEl.className = 'face-status ' + cls;
  }

  // ──────────────────────────────────────────────
  // CARGA DE MODELOS
  // ──────────────────────────────────────────────
  async function loadModels() {
    setStatus('spinner', 'Cargando modelos...', 'scanning');
    await Promise.all([
      faceapi.nets.tinyFaceDetector.loadFromUri(MODEL_PATH),
      faceapi.nets.faceLandmark68TinyNet.loadFromUri(MODEL_PATH),
      faceapi.nets.faceRecognitionNet.loadFromUri(MODEL_PATH),
    ]);
  }

  // ──────────────────────────────────────────────
  // CÁMARA
  // ──────────────────────────────────────────────
  async function startCamera() {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: 'user', width: 640, height: 480 }
      });
      video.srcObject = stream;
      await video.play();
      return true;
    } catch (e) {
      console.warn('[FaceLogin] Cámara no disponible:', e.message);
      return false;
    }
  }

  function stopCamera() {
    if (scanInterval) clearInterval(scanInterval);
    if (video.srcObject) {
      video.srcObject.getTracks().forEach(t => t.stop());
      video.srcObject = null;
    }
  }

  // ──────────────────────────────────────────────
  // LOOP DE DETECCIÓN
  // ──────────────────────────────────────────────
  function startScan() {
    const wrapper = document.querySelector('.face-video-wrapper');
    const opts = new faceapi.TinyFaceDetectorOptions({ inputSize: 224, scoreThreshold: 0.5 });

    scanInterval = setInterval(async () => {
      if (isAuthenticating || !video.srcObject) return;

      const detection = await faceapi
        .detectSingleFace(video, opts)
        .withFaceLandmarks(true)
        .withFaceDescriptor();

      if (!detection) {
        setStatus('camera', 'Buscando rostro...', '');
        wrapper?.classList.remove('scanning', 'success');
        return;
      }

      // Dibujar landmarks en canvas
      canvas.width  = video.videoWidth;
      canvas.height = video.videoHeight;
      const displaySize = { width: video.videoWidth, height: video.videoHeight };
      faceapi.matchDimensions(canvas, displaySize);
      const resized = faceapi.resizeResults(detection, displaySize);
      const ctx = canvas.getContext('2d');
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      faceapi.draw.drawFaceLandmarks(canvas, resized);

      clearInterval(scanInterval); scanInterval = null; isAuthenticating = true;
      await authenticateByFace(Array.from(detection.descriptor));
    }, SCAN_INTERVAL);
  }

  // ──────────────────────────────────────────────
  // AUTENTICACIÓN POR FACE → servidor
  // ──────────────────────────────────────────────
  async function authenticateByFace(descriptor) {
    const pin = document.getElementById('facePin')?.value;
    if (!pin) { faceError.textContent = 'Ingresa tu PIN'; isAuthenticating = false; startScan(); return; }
    try {
      const KL = await window.KL.ready;
      const c = await KL.config();
      const res = await fetch('/v1/auth/face-login', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ tenant: c.tenant_slug, descriptor, pin }) });
      const data = await res.json();
      if (!res.ok || !data.success) throw new Error(data.message || 'Rostro o PIN no reconocido');
      KL.auth.saveSession(data);
      if (!/^\/(?!\/)/.test(data.redirect)) throw new Error('Destino de acceso inválido');
      location.href = data.redirect;
    } catch (error) { faceError.textContent = error.message; isAuthenticating = false; startScan(); }
  }

  // ──────────────────────────────────────────────
  // INICIALIZACIÓN
  // ──────────────────────────────────────────────
  async function init() {
    // Solo iniciar si estamos en loginSection visible
    const loginSection = document.getElementById('loginSection');
    if (!loginSection) return;

    try {
      await loadModels();
      const cameraOk = await startCamera();

      if (!cameraOk) {
        // Sin cámara → mostrar manual directamente
        showManual();
        return;
      }

      setStatus('camera', 'Buscando rostro...', '');
      startScan();

    } catch (e) {
      console.error('[FaceLogin] Error de inicialización:', e);
      showManual();
    }
  }

  // Arrancar solo si la pantalla es de login (no el checador)
  document.addEventListener('DOMContentLoaded', () => {
    const loginSection = document.getElementById('loginSection');
    if (loginSection) init();
  });

  // Exponer para que checador_widget pueda parar el scan
  window.FaceLogin = { stopCamera, startCamera, startScan };

})();
