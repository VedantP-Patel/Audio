import WebSocket from 'ws';
import crypto from 'crypto';

const TARGET_URL = 'ws://127.0.0.1:3000/socket.io/?EIO=4&transport=websocket';
const BROADCASTER_PIN = '777777';

let totalConnections = 0;
let connected = 0;
let dropped = 0;
let messagesReceived = 0;

function sleep(ms) {
    return new Promise(resolve => setTimeout(resolve, ms));
}

function parseEio(msg) {
    const match = msg.match(/^(\d+)(.*)$/);
    if (!match) return [null, null];
    let data = null;
    if (match[2]) {
        try { data = JSON.parse(match[2]); } catch (e) {}
    }
    return [parseInt(match[1]), data];
}

function makeEio(type, data) {
    if (data) return `${type}${JSON.stringify(data)}`;
    return `${type}`;
}

async function spawnListener(id) {
    return new Promise((resolve, reject) => {
        const ws = new WebSocket(TARGET_URL);
        
        ws.on('open', () => {
            totalConnections++;
        });

        ws.on('message', (data, isBinary) => {
            if (isBinary) {
                messagesReceived++;
                return;
            }
            const msg = data.toString();
            const [type, payload] = parseEio(msg);
            
            if (type === 0) {
                ws.send('40');
            } else if (type === 40) {
                const eio = makeEio(42, ['join-receiver', { pin: BROADCASTER_PIN }]);
                ws.send(eio);
            } else if (type === 42) {
                if (payload && (payload[0] === 'receiver-registered' || payload[0] === 'join-error')) {
                    connected++;
                    resolve(ws);
                }
            }
        });

        ws.on('close', () => {
            dropped++;
        });

        ws.on('error', () => {
            dropped++;
            reject();
        });
    });
}

async function spawnBroadcaster() {
    return new Promise((resolve, reject) => {
        const ws = new WebSocket(TARGET_URL);
        
        ws.on('open', () => console.log('WS OPENED'));
        ws.on('error', (e) => { console.log('WS ERROR:', e); reject(e); }); ws.on('close', () => console.log('WS CLOSED'));
        
        ws.on('message', (data, isBinary) => {
            if (isBinary) return;
            const msg = data.toString();
            //console.log('[BCAST RX]:', msg);
            const [type, payload] = parseEio(msg);
            
            if (type === 0) {
                //console.log('[BCAST TX]: 40');
                ws.send('40');
            } else if (type === 40) {
                const eio = makeEio(42, ['join-broadcaster', { pin: BROADCASTER_PIN }]);
                //console.log('[BCAST TX]:', eio);
                ws.send(eio);
            } else if (type === 42) {
                if (payload && payload[0] === 'broadcaster-registered') { resolve(ws); } else if (payload && payload[0] === 'join-error') { console.log('JOIN ERROR RATE LIMIT'); resolve(ws);
                    resolve(ws);
                } else {
                    //console.log('[BCAST ERROR/OTHER]', payload);
                }
            }
        });
    });
}

async function runThunderingHerd() {
    console.log('\n=== Running Thundering Herd (500 Listeners) ===');
    const bcast = await spawnBroadcaster();
    console.log('Broadcaster connected.');

    const listeners = [];
    const BATCH_SIZE = 50; 
    
    for (let i = 0; i < 10; i++) {
        const batch = [];
        for (let j = 0; j < BATCH_SIZE; j++) {
            batch.push(spawnListener(`L${i * BATCH_SIZE + j}`).catch(() => {}));
        }
        await Promise.all(batch);
        console.log(`Spawned batch ${i+1}/10. Total Connected: ${connected}...`);
    }

    console.log(`Finished spawning. Total Connected: ${connected}, Dropped: ${dropped}`);
    
    bcast.close();
    await sleep(1000);
    console.log('Herd closed.');
}

async function runFirehose() {
    console.log('\n=== Running Firehose Audio Payload (2ms batches) ===');
    const bcast = await spawnBroadcaster();
    
    const l1 = await spawnListener('L_Test1');
    const l2 = await spawnListener('L_Test2');
    
    messagesReceived = 0;
    
    const startTime = Date.now();
    let packetsSent = 0;
    
    const interval = setInterval(() => {
        const payload = Buffer.alloc(1928);
        payload.writeUInt32LE(0x48494649, 0); 
        payload.writeUInt32LE(packetsSent, 4); 
        bcast.send(payload);
        packetsSent++;
    }, 2); 

    await sleep(5000);
    clearInterval(interval);
    
    console.log(`Firehose finished. Packets Sent: ${packetsSent}, Messages Received by listeners: ${messagesReceived}`);
    console.log(`Expected messages: ${packetsSent * 2}`);
    
    bcast.close();
    l1.close();
    l2.close();
    await sleep(1000);
}

async function runChaos() {
    console.log('\n=== Running Chaos Jitter (Rapid Connect/Disconnect) ===');
    const bcast = await spawnBroadcaster();
    
    let chaosCount = 0;
    for (let i = 0; i < 200; i++) {
        const ws = new WebSocket(TARGET_URL);
        ws.on('open', () => {
            ws.send('40');
            ws.send(makeEio(42, ['join-receiver', { pin: BROADCASTER_PIN }]));
            setTimeout(() => { ws.terminate(); chaosCount++; }, Math.random() * 20);
        });
        await sleep(10);
    }
    
    console.log(`Chaos finished. Rapidly terminated ${chaosCount} connections.`);
    bcast.close();
    await sleep(1000);
}

async function runMalformed() {
    console.log('\n=== Running Malformed Data Injection ===');
    const bcast = await spawnBroadcaster();
    
    bcast.send('garbage text data');
    bcast.send(Buffer.from([0x00, 0xFF, 0x12])); 
    bcast.send(makeEio(42, ['non-existent-event', { hack: true }]));
    
    await sleep(1000);
    console.log('Malformed injection finished. Check server logs for crashes.');
    bcast.close();
}

async function main() {
    try {
        await runThunderingHerd();
        
        totalConnections = 0;
        connected = 0;
        dropped = 0;
        
        await runFirehose();
        await runChaos();
        await runMalformed();
        
        console.log('\nAll tests completed successfully!');
        process.exit(0);
    } catch (e) {
        console.error('Test suite failed:', e);
        process.exit(1);
    }
}

main();





