document.getElementById('lockLogo').addEventListener('error', event => {
    event.currentTarget.style.display = 'none';
    event.currentTarget.nextElementSibling.style.display = 'block';
});
