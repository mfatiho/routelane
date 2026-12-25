<p align="center">
  <img src="data/icons/hicolor/scalable/apps/io.github.routelane.svg" width="96" alt="RouteLane simgesi">
</p>

<h1 align="center">RouteLane</h1>

<p align="center">
  Her site ve uygulamanın hangi internet bağlantısını kullanacağını siz seçin.<br>
  <a href="README.md">English</a> · <strong>Türkçe</strong>
</p>

RouteLane, birden çok bağlantısı olan bilgisayarlar için bir Linux masaüstü
uygulamasıdır: Ethernet, Wi-Fi, telefon veya USB modem, VPN. Neyin nereden
çıkacağına siz karar verirsiniz. Geri kalan her şey eskisi gibi çalışır.

![RouteLane bağlantılar sayfası](docs/screenshots/tr/connections.png)

## Neler yapar?

- **Bir siteyi veya programı tek bağlantıdan çıkarır.** Örneğin iş sitesi
  VPN'den, geri kalanı Ethernet'ten.
- **Yedeğe geçer.** Ana bağlantı kesilince onu kullanan trafik, onayladığınız
  yedeğe geçer; sonra geri döner.
- **Kotalı hattı korur.** Bağlantı başına kullanımı gösterir, uyarır veya
  isterseniz kota dolmadan bağlantıyı durdurur.
- **Bir siteyi veya ağı engeller.**
- **Site denetler.** Bir sitenin hangi bağlantıyı neden kullandığını gösterir.
- **Bilgileriniz sizde kalır.** Hesap ve RouteLane sunucusu yoktur. Ayarlar,
  kullanım ve geçmiş bilgisayarınızda durur.

## Kurulum

Henüz yayımlanmış bir sürüm yok; RouteLane kaynaktan derlenir. Ubuntu, Debian
veya Fedora ile [Rust](https://rustup.rs) 1.87 ya da daha yenisi gerekir.

```bash
git clone https://github.com/mfatiho/routelane.git
cd routelane
./scripts/install-from-source.sh
```

Betik bir şey kurmadan önce sorar. `sudo` ile değil, normal kullanıcınızla
çalıştırın.

- Diğer seçenekler ve elle derleme (İngilizce):
  [Build and install](docs/development.md#build-and-install)
- RouteLane'in Flatpak ve Snap paketi desteklenmez.

## İlk adımlar

1. RouteLane'i açın, **Bağlantılar** → **Bağlantı ekle** ile kullanacağınız her
   bağlantıyı ekleyin.
2. **Kurallar** → **Kural ekle** ile bir site yazıp bağlantısını seçin.
3. **Etkinleştir**'i seçin. Nelerin değişeceğini okuyun, istenirse parolanızı
   girin.
4. **Ctrl+K**'ye basıp siteyi yazın ve sonucu denetleyin.

Bütün sayfalar [kullanım kılavuzunda](docs/kullanim-kilavuzu.md) anlatılır.

## Bilmeniz iyi olur

- Kural yalnız yazdığınız adı kapsar. `example.com`, `files.example.com`
  adresini içermez.
- Yedeğe geçiş; kablo, adres veya varsayılan rota kaybolunca çalışır. Kablo
  takılıyken operatörün interneti giderse bunu fark etmez.
- Flatpak veya Snap programına henüz bağlantı atanamaz. Site kuralları onlar
  için de geçerlidir.
- RouteLane kendi yönlendirmesini denetler; sitenin açıldığını gösteremez.

## Projenin durumu

RouteLane geliştirme aşamasındadır (sürüm 0.1). Hedeflenen sistemlerin hepsi
henüz denenmedi:

| Sistem | Durum |
| --- | --- |
| Ubuntu 24.04, x86_64 | Güncel özellikler sanal makinede denendi |
| Ubuntu 22.04 ve 26.04, x86_64 | Yalnız ana/yedek geçişi, eski bir sürümde denendi |
| Debian 12/13, Fedora 43/44, bütün aarch64 | Henüz denenmedi |

Ayrıntılar (İngilizce): [Release status](docs/development.md#release-status).

## Belgeler

| Ne yapmak istiyorsunuz? | Belge |
| --- | --- |
| Uygulamayı kullanmak | [Kullanım kılavuzu](docs/kullanim-kilavuzu.md) |
| Terminalden kullanmak veya yapılandırma dosyası yazmak | [Command line](docs/cli.md) (İngilizce) |
| Nasıl çalıştığını ve neyi değiştirebildiğini öğrenmek | [Architecture and security](docs/architecture.md) (İngilizce) |
| Derlemek, test etmek, paketlemek | [Development](docs/development.md) (İngilizce) |
| Hepsini görmek | [Bütün belgeler](docs/README.md) |

## Lisans

GNU Genel Kamu Lisansı, yalnız sürüm 3 (`GPL-3.0-only`). Bkz. [LICENSE](LICENSE).
