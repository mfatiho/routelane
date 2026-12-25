# RouteLane kullanım kılavuzu

[English](user-guide.md) · **Türkçe**

**Bu sayfada:** [Hızlı başlangıç](#hızlı-başlangıç) · [Sayfalar](#beş-sayfa) ·
[Kurallar](#kurallar) · [Uygulamalar](#uygulamalar) ·
[Ana bağlantı ve yedekler](#ana-bağlantı-ve-yedekler) ·
[Kota](#veri-kullanımı-ve-kota) · [Site denetle](#site-denetle) ·
[Tepsi ve kısayollar](#tepsi-ve-kısayollar) ·
[Sorun giderme](#sorun-giderme) · [Verileriniz](#verileriniz)

## Hızlı başlangıç

**1. Bağlantılarınızı ekleyin.** **Bağlantılar** → **Bağlantı ekle**'yi açın, ağ
arayüzünü seçin ve "VINN" gibi tanıyacağınız bir ad verin.

**2. Kural ekleyin.** **Kurallar** → **Kural ekle**'yi açın, bir site, adres
veya ağ yazın ve ona ne olacağını seçin.

**3. Yönlendirmeyi açın.** **Etkinleştir**'i seçin. RouteLane önce bilmeniz
gerekenleri gösterir. Ardından sisteminiz parolanızı isteyebilir.

**4. Denetleyin.** **Ctrl+K**'ye basıp siteyi yazın.

Kaydetmek ile uygulamak ayrı işlerdir. Yönlendirme açıkken bir şeyi
değiştirirseniz geçerli olması için **Yeniden uygula**'yı seçin. Pencereyi
kapatmak yönlendirmeyi kapatmaz. Bilgisayar yeniden başlayınca yönlendirmeyi
tekrar etkinleştirmeniz gerekir.

## Beş sayfa

![Genel Bakış](screenshots/tr/overview.png)

| Sayfa | Ne için? |
| --- | --- |
| **Genel Bakış** | Yönlendirme açık mı, dikkat gerektiren bir şey var mı, hangi bağlantı kullanılıyor |
| **Kurallar** | Site, adres veya ağ için bağlantı seçmek |
| **Uygulamalar** | Program için bağlantı seçmek |
| **Bağlantılar** | Bağlantı eklemek, ana bağlantıyı ve yedekleri seçmek, kullanım ve kota |
| **Olaylar** | Son 30 günde neler olduğunu görmek |

## Kurallar

![Kurallar](screenshots/tr/rules.png)

Her kuralın bir hedefi ve bir işlemi vardır.

| Hedef | Örnek |
| --- | --- |
| Site | `example.com` |
| IP adresi | `203.0.113.10` |
| Ağ | `10.65.201.0/24` |
| Her şey | `*` |

| İşlem | Sonuç |
| --- | --- |
| **Bağlantıya yönlendir** | Seçtiğiniz bağlantıyı kullanır |
| **Ana bağlantıyı kullan** | Ana bağlantıyı veya onaylı yedeğini kullanır |
| **Trafiği engelle** | Çıkmasına izin verilmez |

Kurallar yukarıdan aşağıya denetlenir ve **ilk eşleşen geçerlidir**. Sırayı
satırın menüsünden değiştirirsiniz. Hiçbir kurala uymayan trafik,
[yönlendirme kapsamını](#yönlendirme-kapsamı) değiştirmediğiniz sürece normal
sistem bağlantısını kullanır.

### Site kuralı neyi kapsar?

- **Yalnız yazdığınız adı.** Alt alan adları, indirme sunucuları ve başka
  addaki giriş sayfaları kendi kuralını ister. `*.example.com` henüz
  desteklenmez.
- **Ortak adresleri de.** Aynı sunucu adresini paylaşan siteler aynı kurala
  uyabilir.
- Hizmet çok sayıda ad kullanıyorsa bunun yerine bütün
  [uygulamaya](#uygulamalar) bağlantı atayın.

### İsteğe bağlı iki ayar

Kurallar sayfasının sonundadır ve kapalı gelir. Yönlendirmeyi açarken veya
yeniden uygularken bir kez onaylarsınız.

**Sitelerin yeni adreslerini otomatik ekle.** Siteler adres değiştirir. Bu ayar
açıkken yeni adresler, yeniden sorulmadan sitenin kuralına eklenir. Kapalıyken
Genel Bakış sizi uyarır, siz **Yeniden uygula**'yı seçersiniz. Engelleme
kuralları genişletilmez.

**Site adını yalnız kuralının bağlantısına sor.** Normalde diğer bağlantı da o
siteyi aradığınızı görebilir. Bu ayar açıkken ad yalnız kuralın bağlantısına
sorulur. Şunları kapsamaz:

- kendi güvenli DNS'ini kullanan tarayıcı;
- kuralın bağlantısı kopukken sorulan adlar.

Kapsanamayan siteleri Genel Bakış gösterir. Bu ayar, birçok dağıtımda standart
olan `systemd-resolved`'ı gerektirir; kullanılamıyorsa anahtarın altında yazar.

## Uygulamalar

**Uygulamalar** → **Uygulama ekle**'yi açın, programı ve bağlantısını seçin.

- Yönlendirmeyi açtıktan veya yeniden uyguladıktan sonra programı listedeki
  **Bu bağlantıyla başlat** (ya da **Uygulamayı başlat**) ile açın.
- Program zaten açıksa satırın menüsünden **Çalışan süreçlere uygula**'yı seçin.
  Önceden kurduğu bağlantılar taşınmayabilir.
- **Programın tamamı etkilenir.** Tarayıcının bütün sekmeleri aynı bağlantıyı
  kullanır.
- Uygulama ataması site yönlendirmelerinden önce gelir. Engelleme kuralları
  yine geçerlidir.
- Flatpak ve Snap programları henüz desteklenmez; sisteme kurulu sürümü
  kullanın.

## Bağlantılar

![Bağlantılar](screenshots/tr/connections.png)

### Bağlantı kesilirse

Her bağlantının, ona atadığınız site ve programlar için bir **Bağlantı
kesilirse** ayarı vardır.

| Seçenek | Sonuç |
| --- | --- |
| **Atanmış trafiği engelle** (varsayılan) | Hiçbir şey başka yoldan çıkmaz |
| **Ana bağlantıyı kullan** | Atanmış trafik ana bağlantıdan sürer |
| **Atanmış yönlendirmeyi pasifleştir** | Bağlantı dönene kadar kuralları geçersiz olur |

Trafik asla başka bağlantıdan çıkmamalıysa *engelle* seçeneğini kullanın.

### Ana bağlantı ve yedekler

"Ana bağlantıyı kullan" kuralları ana bağlantıdan çıkar. Yedekleri istediğiniz
sırayla onaylayın.

- Ana bağlantı kesilince yeni bağlantılar kullanılabilir ilk yedeğe geçer. Size
  yeniden sorulmaz.
- Ana bağlantı **5 saniye** kesintisiz hazır olunca geri dönülür.
- Açık bağlantılar taşınmaz; görüşme veya indirme yeniden bağlanmak zorunda
  kalabilir.
- Onaylı bağlantı kalmazsa bu trafik engellenir.

RouteLane kablonun, adresin veya varsayılan rotanın kaybolduğunu fark eder.
Kablo takılıyken operatörünüzdeki kesintiyi **fark etmez**.

### Yönlendirme kapsamı

| Seçenek | Sonuç |
| --- | --- |
| **Yalnız kuralları yönlendir** (varsayılan) | Diğer trafik normal sistem bağlantısında kalır |
| **Tüm trafiği yönlendir** | Diğer trafik de ana bağlantıyı ve yedeklerini kullanır |

"Tüm trafiği yönlendir" kesintide mobil veri tüketebilir; sanal makinelere
erişimi ve başka VPN yazılımlarını etkileyebilir.

### Sistemin ana bağlantısı

RouteLane'de seçtiğiniz ana bağlantı, Linux'un diğer trafik için kullandığı
bağlantıyı değiştirmez. İkisi farklıysa **Sistemde ana bağlantı yap** ile
sistemin IPv4 önceliğini değiştirebilirsiniz. Değişiklik RouteLane kapandıktan
sonra da kalır; **Önceki önceliği geri al** ile geri dönersiniz.
NetworkManager 1.44 veya daha yenisi gerekir.
[Teknik ayrıntılar](system-primary.md)

## Veri kullanımı ve kota

![Kullanım ayrıntıları](screenshots/tr/usage.png)

Kullanımını ve grafiklerini görmek için bir bağlantıyı seçin. Rakamlar yalnız
RouteLane'in değil, **o ağ arayüzünden geçen her şeyin** toplamıdır. Yaklaşıktır
ve RouteLane çalışmadığında geçen süre sayılmaz.

### Kota ayarlama

![Kota penceresi](screenshots/tr/quota.png)

1. Bağlantıyı seçin, ardından **Kota ayarla**'yı açın.
2. **Kota sınırı kullan**'ı açıp aylık kotayı ve yenilenme gününü girin.
3. **Bu dönem kullanılan** değerini operatörünüzün gösterdiği rakama eşitleyin.
4. Ne zaman uyarılacağınızı seçin (varsayılan %80).

Aşağıdaki durdurma ayarını açmadıkça RouteLane yalnız uyarır.

### Kota dolmadan durdurma

Aynı pencerede **Kota dolmadan bağlantıyı durdur**'u açın, sonra yönlendirmeyi
etkinleştirin veya yeniden uygulayın. Kapalı gelir ve bir kez onaylanır.

Durdurma noktasında (varsayılan %95):

- o bağlantıdan çıkan her şey durur; açık indirmeler ve sanal makineler de;
- hiçbir şey başka bağlantıya geçmez;
- modemin sayfası gibi kendi yerel ağı açık kalır.

Yeni dönem başlayınca, kotayı artırınca veya Genel Bakış'ta **Bu dönem yine de
kullan**'ı seçince yeniden açılır.

**Pay bırakın.** Durdurma noktasına yaklaşınca kullanım 2 saniyede bir ölçülür;
hızlı bir indirme noktayı biraz aşabilir. Durdurma yalnız yönlendirme açıkken
çalışır.

## Site denetle

![Site denetle](screenshots/tr/site-check.png)

**Ctrl+K**'ye basın; bir ad, adres veya web bağlantısı yazıp **Denetle**'yi
seçin. Hangi bağlantıyı kullandığını, buna hangi kuralın karar verdiğini ve
bağlantılarınızın DNS sunucularının farklı yanıt verip vermediğini görürsünüz.

Yanıt **yeni** bağlantılar içindir. Uygulamalar sayfasındaki programlar kendi
bağlantısını kullanır. Sonuç, sitenin açıldığını göstermez.

## Tepsi ve kısayollar

Tepsi menüsünden durumu görür, yönlendirmeyi açıp kapatır, bir bağlantıyı açar,
site denetler veya kural eklersiniz. **Arayüzden çık** yalnız pencereyi kapatır;
yönlendirme sürer.

Simge yalnız masaüstünüz tepsi simgelerini destekliyorsa görünür. GNOME bunun
için bir eklenti ister.

| Tuş | İşlem |
| --- | --- |
| Ctrl+K | Site denetle |
| Ctrl+N | Bulunduğunuz sayfaya ekle |
| Ctrl+F | Ara |
| Alt+1 … Alt+5 | Sayfaya geç |
| F5 | Durumu yenile |
| F10 | Ana menü |
| Ctrl+, | Tercihler ve dil |
| Ctrl+? | Bütün kısayollar |
| Esc | Kapat veya iptal et |

## Sorun giderme

| Sorun | Ne yapmalı? |
| --- | --- |
| Site kuralına uymuyor | Ctrl+K ile denetleyin. İsterse **Yeniden uygula**'yı seçin, sonra sayfayı yeniden açın |
| Sitenin bir bölümü veya indirme çalışmıyor | Büyük olasılıkla başka bir ad kullanıyor. O ad için kural ekleyin veya uygulamaya bağlantı atayın |
| Genel Bakış yeni DNS adresi bildiriyor | **Yeniden uygula**'yı seçin veya otomatik adres eklemeyi açın |
| Kaydettiğim değişiklik işe yaramıyor | Kaydetmek uygulamak değildir: **Yeniden uygula**'yı seçin |
| Parola penceresi çıkmıyor | Masaüstünüzde bir Polkit aracısı çalışmalı; çoğu masaüstünde hazır gelir |
| Bağlantı "durduruldu" görünüyor | Kotası dolmak üzere. Kotayı artırın veya **Bu dönem yine de kullan**'ı seçin |
| Atanan her şey engelleniyor | Bağlantı kopuk ve engellemeye ayarlı. Bağlanın veya **Bağlantı kesilirse** ayarını değiştirin |
| Kurulumda sorun var | `routelanectl doctor` çalıştırın; hiçbir şeyi değiştirmez, çözüm önerir |
| Pencere beklenmedik biçimde kapanıyor | `journalctl --user -g routelane --since "-10 min"` çıktısını hata bildiriminize ekleyin |

## Verileriniz

RouteLane'in sunucusu yoktur ve veri toplamaz. Bu dosyaları yalnız siz
okuyabilirsiniz:

| Dosya | İçerik |
| --- | --- |
| `~/.config/routelane/config.json` | Bağlantılar ve kurallar |
| `~/.config/routelane/usage-settings.json` | Kotalar |
| `~/.local/state/routelane/usage-v1.json` | Günlük kullanım |
| `~/.local/state/routelane/events-v1.jsonl` | Olaylar: 30 gün, en çok 5.000 kayıt |

Geçmişi Olaylar sayfasından temizleyebilirsiniz. Bağlandığınız adresleri
içermez, ancak kuralı olan sitelerin adları geçebilir.

## Kaldırma

Önce yönlendirmeyi kapatın, sonra paketi kaldırın:

```bash
routelanectl deactivate
sudo apt remove routelane    # Ubuntu, Debian
sudo dnf remove routelane    # Fedora
```

Ayarlarınız yukarıdaki klasörlerde kalır; gerekmiyorsa silebilirsiniz.
