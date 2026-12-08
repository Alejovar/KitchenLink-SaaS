/**
 * manager_users_face.js
 * Maneja el modal de registro facial en manager_users.php.
 * Añade: columna de rostro en tabla, botón de registrar/actualizar rostro,
 * captura de descriptor, consentimiento y alta mediante /v1/attendance/face/enroll
 *
 * Depende de: manager_users.js (para la tabla) y face-api.js
 */

(function () {
  'use strict';

  const MODEL_PATH = '/src/face-models';
  let modelsLoaded = false;
  let cameraStream = null;
  let faceRegInterval = null;
  let targetUserId = null;
  let lastDescriptor = null;

  // ── REFERENCIAS DOM ───────────────────────────
  const faceModal       = document.getElementById('faceModal');
  const faceModalTitle  = document.getElementById('faceModalTitle');
  const faceModalSub    = document.getElementById('faceModalSubtitle');
  const faceRegStatus   = document.getElementById('faceRegStatus');
  const faceRegVideo    = document.getElementById('faceRegVideo');
  const faceRegCanvas   = document.getElementById('faceRegCanvas');
  const btnCapture      = document.getElementById('btnCaptureFace');
  const btnDelete       = document.getElementById('btnDeleteFace');
  const btnCancel       = document.getElementById('cancelFaceModal');

  // ── UTILIDADES ────────────────────────────────
  const STATUS_ICONS = { '✓': 'circle-check', '⚠': 'triangle-exclamation', '✗': 'circle-xmark' };
  function setStatus(text, color = '#7f00ff') {
    if (!faceRegStatus) return;
    const icon = STATUS_ICONS[text.charAt(0)];
    faceRegStatus.textContent = icon ? text.slice(1).trim() : text; // texto plano (puede traer mensajes del servidor)
    if (icon) { const i = document.createElement('i'); i.className = `fas fa-${icon}`; i.setAttribute('aria-hidden', 'true'); i.style.marginRight = '6px'; faceRegStatus.prepend(i); }
    faceRegStatus.style.color = color;
  }

  // ── MODELOS ───────────────────────────────────
  async function ensureModels() {
    if (modelsLoaded) return;
    setStatus('Cargando modelos de reconocimiento...', '#888');
    await Promise.all([
      faceapi.nets.tinyFaceDetector.loadFromUri(MODEL_PATH),
      faceapi.nets.faceLandmark68TinyNet.loadFromUri(MODEL_PATH),
      faceapi.nets.faceRecognitionNet.loadFromUri(MODEL_PATH),
    ]);
    modelsLoaded = true;
  }

  // ── CÁMARA ────────────────────────────────────
  async function startRegCamera() {
    try {
      cameraStream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: 'user', width: 480, height: 360 }
      });
      faceRegVideo.srcObject = cameraStream;
      await faceRegVideo.play();
      return true;
    } catch (e) {
      setStatus('⚠ Cámara no disponible: ' + e.message, '#e74c3c');
      return false;
    }
  }

  function stopRegCamera() {
    if (faceRegInterval) { clearInterval(faceRegInterval); faceRegInterval = null; }
    if (cameraStream) { cameraStream.getTracks().forEach(t => t.stop()); cameraStream = null; }
    if (faceRegVideo) faceRegVideo.srcObject = null;
  }

  // ── LOOP DE VISTA PREVIA ──────────────────────
  function startPreviewLoop() {
    const opts = new faceapi.TinyFaceDetectorOptions({ inputSize: 224, scoreThreshold: 0.5 });

    faceRegInterval = setInterval(async () => {
      if (!cameraStream) return;

      const detection = await faceapi
        .detectSingleFace(faceRegVideo, opts)
        .withFaceLandmarks(true)
        .withFaceDescriptor();

      faceRegCanvas.width  = faceRegVideo.videoWidth;
      faceRegCanvas.height = faceRegVideo.videoHeight;
      const ctx = faceRegCanvas.getContext('2d');
      ctx.clearRect(0, 0, faceRegCanvas.width, faceRegCanvas.height);

      if (!detection) {
        lastDescriptor = null;
        setStatus('Coloca tu rostro frente a la cámara...', '#888');
        return;
      }

      const ds = { width: faceRegVideo.videoWidth, height: faceRegVideo.videoHeight };
      faceapi.matchDimensions(faceRegCanvas, ds);
      const resized = faceapi.resizeResults(detection, ds);
      faceapi.draw.drawFaceLandmarks(faceRegCanvas, resized);

      lastDescriptor = detection.descriptor;
      setStatus('✓ Rostro detectado. Pulsa "Capturar Rostro": se tomarán 5 fotos con ángulos distintos.', '#27ae60');
    }, 800);
  }

  // ── ABRIR MODAL FACIAL ────────────────────────
  async function openFaceModal(userId, userName, hasFace) {
    targetUserId = userId;
    if (faceModalTitle) faceModalTitle.textContent = hasFace ? 'Actualizar Rostro' : 'Registrar Rostro';
    if (faceModalSub)   faceModalSub.textContent   = `Empleado: ${userName}`;
    if (btnDelete)      btnDelete.style.display = hasFace ? 'inline-flex' : 'none';

    lastDescriptor = null;
    faceModal.classList.add('active');

    try {
      await ensureModels();
      const ok = await startRegCamera();
      if (ok) startPreviewLoop();
    } catch (e) {
      setStatus('Error: ' + e.message, '#e74c3c');
    }
  }

  function closeFaceModal() {
    stopRegCamera();
    faceModal.classList.remove('active');
    targetUserId = null;
    lastDescriptor = null;
    setStatus('Iniciando cámara...');
  }

  // ── CAPTURAR Y GUARDAR ────────────────────────
  async function captureAndSave() {
    if (!lastDescriptor) {
      setStatus('⚠ No se detectó ningún rostro. Inténtalo de nuevo.', '#e74c3c');
      return;
    }
    if (!targetUserId) return;
    if (!document.getElementById('faceConsent')?.checked) { setStatus('Debes aceptar el aviso de privacidad.', '#e74c3c'); return; }

    btnCapture.disabled = true;
    // Varias muestras (frente, izquierda, derecha, barbilla arriba, frente): mejor reconocimiento
    // con distinta postura y luz. face_capture.js comprueba la calidad de cada una.
    if (faceRegInterval) { clearInterval(faceRegInterval); faceRegInterval = null; }
    let descriptors;
    try {
      descriptors = await window.KLFace.captureSamples(faceRegVideo, {
        onStatus: (text, cls) => setStatus(text, cls === 'warning' ? '#e67e22' : '#7f00ff'),
        onDetection: (det) => {
          faceRegCanvas.width  = faceRegVideo.videoWidth;
          faceRegCanvas.height = faceRegVideo.videoHeight;
          const ds = { width: faceRegVideo.videoWidth, height: faceRegVideo.videoHeight };
          faceapi.matchDimensions(faceRegCanvas, ds);
          const ctx = faceRegCanvas.getContext('2d');
          ctx.clearRect(0, 0, faceRegCanvas.width, faceRegCanvas.height);
          faceapi.draw.drawFaceLandmarks(faceRegCanvas, faceapi.resizeResults(det, ds));
        },
        shouldStop: () => !cameraStream,
      });
    } catch (e) {
      setStatus('✗ ' + e.message, '#e74c3c');
      btnCapture.disabled = false;
      if (cameraStream) startPreviewLoop();
      return;
    }
    setStatus('Guardando...', '#7f00ff');

    try {
      const res  = await fetch('/v1/attendance/face/enroll', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          user_id:    targetUserId,
          descriptors,
          consent: { accepted: true, notice_version: "v0-draft" }
        })
      });
      const data = await res.json();

      if (data.success) {
        setStatus('✓ Rostro guardado correctamente.', '#27ae60');
        setTimeout(() => {
          closeFaceModal();
          // Refrescar la tabla
          if (typeof loadUsers === 'function') loadUsers();
          else location.reload();
        }, 1200);
      } else {
        setStatus('✗ ' + data.message, '#e74c3c');
        if (cameraStream) startPreviewLoop();
      }
    } catch (e) {
      setStatus('Error de conexión.', '#e74c3c');
    } finally {
      btnCapture.disabled = false;
    }
  }

  // ── ELIMINAR ROSTRO ───────────────────────────
  async function deleteFace() {
    if (!targetUserId || !confirm('¿Eliminar el rostro registrado de este empleado?')) return;

    setStatus('Eliminando...', '#e74c3c');
    try {
      const res  = await fetch(`/v1/attendance/face/${encodeURIComponent(targetUserId)}`, { method: 'DELETE' });
      const data = await res.json();
      if (data.success) {
        setStatus('✓ Rostro eliminado.', '#888');
        setTimeout(() => {
          closeFaceModal();
          if (typeof loadUsers === 'function') loadUsers();
          else location.reload();
        }, 900);
      } else {
        setStatus('✗ ' + data.message, '#e74c3c');
      }
    } catch (e) {
      setStatus('Error de conexión.', '#e74c3c');
    }
  }

  // ── EVENTOS ───────────────────────────────────
  if (btnCapture) btnCapture.addEventListener('click', captureAndSave);
  if (btnDelete)  btnDelete.addEventListener('click',  deleteFace);
  if (btnCancel)  btnCancel.addEventListener('click',  closeFaceModal);

  // Cerrar con click en overlay
  if (faceModal) {
    faceModal.addEventListener('click', (e) => {
      if (e.target === faceModal) closeFaceModal();
    });
  }

  // ── HOOK EN LA TABLA DE USUARIOS ─────────────
  // Escucha el evento personalizado que manager_users.js debería disparar al renderizar la tabla.
  // O usamos MutationObserver para añadir botones de facial a las filas.
  const tbody = document.getElementById('usersTableBody');
  if (tbody) {
    const observer = new MutationObserver(() => {
      document.querySelectorAll('[data-face-btn]').forEach(btn => {
        if (btn._faceListenerAttached) return;
        btn._faceListenerAttached = true;
        btn.addEventListener('click', () => {
          openFaceModal(
            parseInt(btn.dataset.userId),
            btn.dataset.userName,
            btn.dataset.hasFace === '1'
          );
        });
      });
    });
    observer.observe(tbody, { childList: true, subtree: true });
  }

  // Exponer para que manager_users.js pueda llamarlo al renderizar filas
  window.FaceManager = { openFaceModal };

})();
