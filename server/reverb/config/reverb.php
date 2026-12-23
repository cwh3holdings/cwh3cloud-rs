<?php

return [
    'default' => 'reverb',

    'servers' => [
        'reverb' => [
            'host' => '127.0.0.1',
            'port' => env('REVERB_SERVER_PORT', 8002),
            'path' => '',
            'hostname' => null,
            'options' => ['tls' => []],
            'max_request_size' => 10_000,
            'scaling' => ['enabled' => false],
            'pulse_ingest_interval' => 15,
            'telescope_ingest_interval' => 15,
        ],
    ],

    'apps' => [
        'provider' => 'sites',
        'path' => env('REVERB_APPS_FILE', '/var/lib/cwh3/reverb/apps.json'),
        // PHP's own event loop can't watch more than 1,024 files and connections at once.
        'total_connections' => 900,
    ],
];
