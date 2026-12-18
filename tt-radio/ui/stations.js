// Built-in station catalogue. Every stream URL was checked on 14 Dec 2026.
// Stations found through search are stored on the device, not here.
window.RADIO_CATALOGUE = (() => {
  const power = (slug, logo) => ({
    url: `https://listen.powerapp.com.tr/${slug}/256/chunks.m3u8`,
    logo: `https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_${logo}.png?v=10`,
    country: 'TR',
    codec: 'AAC 256'
  });
  const stations = [
    { id: 'joy-fm', name: 'Joy FM', url: 'https://playerservices.streamtheworld.com/api/livestream-redirect/JOY_FM128AAC.aac', logo: 'https://mediacdns.karnaval.com/stationsites/joyfm/assets/styles/images/apple_touch-icon.png', country: 'TR', codec: 'AAC 128' },
    { id: 'fenomen', name: 'Radyo Fenomen', url: 'https://live.radyofenomen.com/fenomen/256/chunks.m3u8', logo: 'https://cdn.radyofenomen.com/artwork/logo20.png', country: 'TR', codec: 'AAC 256' },
    { id: 'voyage', name: 'Radyo Voyage', url: 'https://dygedge.radyotvonline.net/radyovoyage/playlist.m3u8', logo: 'https://radyovoyage.com/vyg-logo.png', country: 'TR', codec: 'AAC 128' },
    { id: 'power-smooth-jazz', name: 'Power Smooth Jazz', ...power('powersmoothjazz', 47) },
    { id: 'power-smooth', name: 'Power Smooth', ...power('powersmooth', 2634) },
    { id: 'power-pop', name: 'Power Pop', ...power('powerpop', 624) },
    { id: 'power-xl', name: 'Power XL', ...power('powerextralounge', 38) },
    { id: 'power-dance', name: 'Power Dance', ...power('powerdance', 40) },
    { id: 'radyo-45lik', name: "Radyo 45'lik", url: 'https://stream.radyo45lik.com:4545/', logo: 'https://radyo45lik.com/wp-content/uploads/2022/11/cropped-45lik-logo_2020-sade_guncel-fav2-180x180.png', country: 'TR', codec: 'AAC 128' },
    { id: 'power-deep', name: 'Power Deep', ...power('powerdeep', 637) },
    { id: 'power-earth', name: 'Power Earth', ...power('powerearth', 2408) },
    { id: 'power-fm', name: 'Power FM', url: 'https://live.powerapp.com.tr/powerfmadver/256/playlist.m3u8', logo: 'https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_37.png?v=10', country: 'TR', codec: 'AAC 256' },
    { id: 'trt3', name: 'TRT 3', url: 'https://rd-trtradyo3.medya.trt.com.tr/master.m3u8', logo: 'https://cdn-i.pr.trt.com.tr/trtdinle//w360/q70/12467462.jpeg', country: 'TR', codec: 'AAC' },
    { id: 'radyo-alaturka', name: 'Radyo Alaturka', url: 'https://yayin.jumboserver.net:9100/stream', logo: 'https://radyoalaturka.com.tr/site/assets/img/alaturkaLogo.png', country: 'TR', codec: 'MP3' },
    { id: 'kral-pop', name: 'Kral Pop', url: 'https://dygedge.radyotvonline.net/kralpop/playlist.m3u8', country: 'TR', codec: 'AAC' },
    { id: 'virgin-tr', name: 'Virgin Radio Türkiye', url: 'https://playerservices.streamtheworld.com/api/livestream-redirect/VIRGIN_RADIOAAC.aac', country: 'TR', codec: 'AAC' },

    { id: 'kiss-925', name: 'KISS 92.5', url: 'https://rogers-hls.leanstream.co/rogers/tor925.stream/playlist.m3u8', country: 'CA', codec: 'HE-AAC 48' },
    { id: 'virgin-999', name: 'Virgin Radio 99.9', url: 'https://playerservices.streamtheworld.com/api/livestream-redirect/CKFMFMAAC.aac', country: 'CA', codec: 'AAC' },
    { id: 'cbc-music', name: 'CBC Music', url: 'https://cbcradiolive.akamaized.net/hls/live/2041057/ES_R2ETR/master.m3u8', country: 'CA', codec: 'AAC' },

    { id: 'capital-london', name: 'Capital London', url: 'https://media-ssl.musicradio.com/CapitalMP3', country: 'GB', codec: 'MP3 128' },
    { id: 'bbc-world-service', name: 'BBC World Service', url: 'https://stream.live.vc.bbcmedia.co.uk/bbc_world_service', logo: 'https://rmp.files.bbci.co.uk/rmp-shared-assets/1.4.0/img/network-logos/national/bbc_world_service_colour.svg', country: 'GB', codec: 'MP3' },

    { id: 'antenne-bayern', name: 'Antenne Bayern', url: 'https://stream.antenne.de/antenne/stream/mp3', country: 'DE', codec: 'MP3 128' },

    { id: 'fip', name: 'FIP', url: 'https://icecast.radiofrance.fr/fip-hifi.aac', logo: 'https://upload.wikimedia.org/wikipedia/commons/thumb/1/16/FIP_logo_2021.svg/960px-FIP_logo_2021.svg.png', country: 'FR', codec: 'AAC' },
    { id: 'nrj-paris', name: 'NRJ Paris', url: 'https://streaming.nrjaudio.fm/ou5k6tirv93h', logo: 'https://cdn.uc.assets.prezly.com/b1be11c1-7593-48e0-b0d3-dfedd93ef5a2/-/preview/512x512/-/format/png/Newsroom%20Icon-NRJ.png', country: 'FR', codec: 'MP3 128' },

    { id: 'radio-paradise', name: 'Radio Paradise', url: 'https://stream.radioparadise.com/aac-320', logo: 'https://radioparadise.com/apple-touch-icon.png', country: 'US', codec: 'AAC 320' }
  ];

  const collections = [
    { id: 'tr', code: 'TR', name: { en: 'Türkiye', tr: 'Türkiye' }, ids: ['joy-fm', 'fenomen', 'power-fm', 'kral-pop', 'virgin-tr', 'radyo-45lik', 'radyo-alaturka', 'trt3', 'voyage', 'power-pop', 'power-dance', 'power-smooth', 'power-smooth-jazz', 'power-xl', 'power-deep', 'power-earth'] },
    { id: 'ca', code: 'CA', name: { en: 'Canada', tr: 'Kanada' }, ids: ['kiss-925', 'virgin-999', 'cbc-music'] },
    { id: 'gb', code: 'GB', name: { en: 'United Kingdom', tr: 'Birleşik Krallık' }, ids: ['capital-london', 'bbc-world-service'] },
    { id: 'de', code: 'DE', name: { en: 'Germany', tr: 'Almanya' }, ids: ['antenne-bayern'] },
    { id: 'fr', code: 'FR', name: { en: 'France', tr: 'Fransa' }, ids: ['fip', 'nrj-paris'] },
    { id: 'no-ads', code: null, name: { en: 'Music without ads', tr: 'Reklamsız müzik' }, ids: ['radio-paradise', 'fip'] }
  ];

  const favorites = ['joy-fm', 'fenomen', 'voyage', 'power-smooth-jazz', 'power-smooth', 'power-pop', 'power-xl', 'power-dance', 'radyo-45lik', 'power-deep', 'power-earth', 'power-fm', 'trt3', 'radyo-alaturka'];

  return { stations, collections, favorites };
})();
