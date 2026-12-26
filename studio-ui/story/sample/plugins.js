// Three model plugins for the sample page. Kling's facts are copied from the contract. The other two are made up.
const wide = ['21:9', '16:9', '9:16', '1:1', '4:3', '3:4'], big = ['720p', '1080p', '4k'], secs = { min: 3, max: 30, step: 1 };
const mode = (id, name, accepts, more) => ({ id, name, makes: 'video', accepts: { first_frame: 'no', last_frame: 'no', references: 0, ...accepts }, prompt_max: 11000, seconds: secs, sizes: big, aspects: wide, sound: 'always', seed: false, options: [], ...more });

export const PLUGINS = [
  {
    id: 'kling', version: '1.0.0', type: 'online', name: 'Kling', maker: 'LogicCut Studio', about: 'Makes video from text and pictures with your own Kling API key.', included: true, stand_in: false, finds: true,
    links: { docs: 'https://kling.ai/document-api/api/get-started/authentication', get_key: 'https://kling.ai/dev/api-key', terms: 'https://kling.ai/document-api/guides/protocols/paid-service', privacy: 'https://kling.ai/document-api/guides/protocols/privacy-policy' },
    api_hosts: ['api-singapore.klingai.com'], file_hosts: ['files.kling.example.com'], sign_in: { type: 'bearer', label: 'API key' },
    pricing: { currency: 'USD', checked: '2026-12-21', source: 'https://kling.ai/document-api/pricing/base/video' },
    bills: 'The plugin finds the bill at /data/0/billing. Only rows with charge_type "cash" are money there. Studio asks you about the others. Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill.',
    unconfirmed: ['The host that finished clips are downloaded from is not in the documentation. This sample uses a made-up one.', 'No rule was found on whether a clip that fails, or that the content rules stop, is charged. Studio counts your estimate for it.', 'When an answer is lost, Studio looks for the clip by a number of its own. The documentation does not say how an answer repeats that number. If Kling does not repeat it, Studio cannot tell whether a clip is yours.', 'The documentation says Base64 pictures are accepted, but not whether a data prefix is allowed.', 'Sound is described for reference video. It is assumed for the other two ways.', 'The connection test assumes that an unknown task number is not an error.'],
    models: [{
      id: 'kling-4-0', name: 'Kling 4.0', license: { name: 'Kling API terms', url: 'https://kling.ai/document-api/guides/protocols/paid-service', commercial: 'check' },
      prices: [['720p', '0.157'], ['1080p', '0.235'], ['4k', '0.549']].map(([size, amount]) => ({ when: { size }, charges: [{ per: 'output_second', amount }] })),
      modes: [mode('text', 'Text to video'), mode('image', 'Picture to video', { first_frame: 'required', last_frame: 'optional' }, { aspects: 'first_frame', pictures: { max_total: 10 } }), mode('omni', 'References to video', { first_frame: 'optional', last_frame: 'optional', references: 10 }, { pictures: { max_total: 10 }, tag: { in_prompt: '@image_{n}' } })],
    }],
  },
  {
    id: 'practice', version: '1.0.0', type: 'online', name: 'Practice model', maker: 'LogicCut Studio', about: 'A made-up model for trying Studio. It returns drawings, never real footage.', included: true, stand_in: true,
    links: {}, api_hosts: ['127.0.0.1:8099'], file_hosts: ['127.0.0.1:9'], sign_in: { type: 'bearer', label: 'Practice key' }, pricing: { currency: 'USD', checked: '2026-12-21', source: '' }, unconfirmed: [],
    models: [{
      id: 'practice-1', name: 'Practice 1', license: { name: 'Sample only', url: '', commercial: 'no' }, prices: [{ when: {}, charges: [{ per: 'output_second', amount: '0.05' }] }],
      modes: [mode('any', 'Text and pictures', { first_frame: 'optional', references: 4 }, { pictures: { max_total: 4 }, prompt_max: 4000, seconds: [4, 6, 8, 10], sizes: ['720p', '1080p'], aspects: ['16:9', '9:16'], sound: 'choice', seed: true, options: [{ id: 'detail', label: 'Detail', type: 'choice', choices: ['draft', 'fine'], default: 'fine' }, { id: 'steady', label: 'Steady camera', type: 'switch', default: false }], tag: { in_prompt: 'picture {n}' } })],
    }],
  },
  {
    id: 'comfyui-video', version: '1.0.0', type: 'comfyui', name: 'ComfyUI on this computer', maker: 'A sample maker', about: 'Runs a video workflow in a ComfyUI you already have. Nothing leaves this computer.', included: false, stand_in: false,
    links: {}, api_hosts: [], file_hosts: [], sign_in: null, pricing: null, unconfirmed: [],
    models: [{ id: 'local-video', name: 'Local workflow', license: { name: 'Depends on the model file you use', url: '', commercial: 'check' }, prices: [], needs_files: ['example-video-model.safetensors'],
      modes: [mode('video', 'Picture to video', { first_frame: 'required' }, { prompt_max: 4000, seconds: { min: 1, max: 5, step: 1 }, sizes: ['480p'], aspects: ['16:9', '9:16'], sound: 'never', seed: true })] }],
  },
];
/** What the sample page finds when you choose a plugin folder. */
export const FOUND = {
  id: 'harbor', version: '0.3.0', type: 'online', name: 'Harbor Video', maker: 'A sample maker', about: 'A made-up plugin that shows what installing looks like.', included: false, stand_in: true,
  links: { docs: 'https://harbor.example.com/docs' }, api_hosts: ['api.harbor.example.com'], file_hosts: ['*.files.harbor.example.com'], sign_in: { type: 'header', name: 'x-api-key', label: 'API key' }, pricing: null, unconfirmed: ['Prices are not in this plugin.'],
  models: [{ id: 'harbor-1', name: 'Harbor 1', license: { name: 'Harbor terms', url: 'https://harbor.example.com/terms', commercial: 'check' }, prices: [], modes: [mode('text', 'Text to video', {}, { seconds: [5, 10], sizes: ['1080p'], sound: 'never', seed: true })] }],
};
