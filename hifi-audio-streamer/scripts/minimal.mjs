import WebSocket from 'ws';

const TARGET_URL = 'ws://127.0.0.1:3000/socket.io/?EIO=4&transport=websocket';

const ws = new WebSocket(TARGET_URL);

ws.on('open', () => {
    console.log('OPEN');
    setTimeout(() => {
        console.log('Sending 40');
        ws.send('40');
        
        setTimeout(() => {
            console.log('Sending 42...');
            ws.send('42["join-broadcaster",{"pin":"777777"}]');
        }, 1000);
    }, 1000);
});

ws.on('message', (data, isBinary) => {
    console.log('MSG BINARY:', isBinary, 'DATA:', data.toString());
});

ws.on('close', () => console.log('CLOSED'));
ws.on('error', (e) => console.log('ERROR', e));

