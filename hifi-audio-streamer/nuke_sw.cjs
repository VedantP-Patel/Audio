const fs = require('fs');
const files = ['src/broadcaster.html', 'src/receiver.html', 'src/index.html'];
const snippet = `
<script>
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.getRegistrations().then(function(registrations) {
      for(let registration of registrations) {
        registration.unregister();
      }
    });
  }
</script>
`;

for (const f of files) {
    if (!fs.existsSync(f)) continue;
    let content = fs.readFileSync(f, 'utf8');
    if (!content.includes('registration.unregister()')) {
        content = content.replace('</head>', snippet + '</head>');
        fs.writeFileSync(f, content, 'utf8');
    }
}
console.log('Injected Service Worker unregister script.');
