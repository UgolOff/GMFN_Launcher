import type { PlayState } from './play-screen';

export const demoLibrary: PlayState = {
  instances: [
    {
      id: 'cba853da-3446-4801-b420-0747babcd64c',
      name: 'Выживание',
      versionId: '1.21.4',
    },
    {
      id: 'd6ff8667-6bf8-45da-9c59-5345a5b851a0',
      name: 'Для модов',
      versionId: '1.21.4',
      loader: { kind: 'fabric', version: '0.20.1' },
      bannerUrl: 'https://launchercontent.mojang.com/v2/images/1.21.4building.jpg',
    },
  ],
  selectedInstance: 'cba853da-3446-4801-b420-0747babcd64c',
};
