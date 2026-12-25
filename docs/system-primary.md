# Sistemin ana bağlantısı

"Sistemde ana bağlantı yap" işleminin ne yaptığını, neyi değiştirmediğini ve
nasıl geri alındığını anlatır.

**Son güncelleme:** 25 Aralık 2026

## Neden var?

Varsayılan kapsamda (`PreserveSystem`), hiçbir kurala uymayan trafiğin yolunu
işletim sistemi seçer. RouteLane'de Ethernet'i ana bağlantı yapmanız, sistemin
de Ethernet'i kullandığı anlamına gelmez. Örneğin USB modemin önceliği daha
yüksekse şirket içi adresler de modeme gidebilir.

RouteLane bu farkı Genel Bakış'ta ve tepside gösterir. Düzeltmek ayrı bir
işlemdir ve onayınızı ister. Yönlendirmeyi etkinleştirmek bunu kendiliğinden
yapmaz.

## Nasıl kullanılır?

1. **Bağlantılar** sayfasında belirli bir **Ana bağlantı** seçin. "Sistem
   varsayılanı" seçiliyken değişiklik yapılmaz.
2. Sayfanın altında **Sistemde ana bağlantı yap**'ı seçin.
3. Eski ve yeni önceliği okuyup onaylayın. Sistem parolanızı isteyebilir.

Geri dönmek için aynı yerde **Önceki önceliği geri al**'ı seçin.

## Ne değişir, ne değişmez?

| Değişir | Değişmez |
| --- | --- |
| Seçilen NetworkManager profilinin IPv4 önceliği (`ipv4.route-metric`) | Diğer bağlantıların profilleri |
| Bu profilin varsayılan önceliği kullanan diğer rotaları | DNS ve IPv6 ayarları |
| | Otomatik bağlanma; bağlantının açık veya kapalı olması |

- Değişiklik RouteLane kapandıktan sonra da kalır.
- Bağlantı kesilmez, ancak bazı oturumlar yeniden bağlanabilir.
- Daha sonra başka bir araç önceliği değiştirirse RouteLane onunla yarışmaz,
  yalnız gösterir.

## Ne zaman kullanılamaz?

- NetworkManager 1.44'ten eskiyse veya ağı başka bir araç yönetiyorsa.
- Bağlantı kapalıysa, IPv4 adresi veya ağ geçidi yoksa.
- Bağımsız bir Ethernet veya Wi-Fi profili değilse (örneğin VPN).
- Başka bir çıkışın önceliği zaten en yüksekse (0), varsayılan rotalar eşit ya
  da karmaşıksa, profil özel rota tablosu kullanıyorsa.

Bu durumlarda RouteLane nedenini söyler ve daha riskli bir yola başvurmaz.

## Güvenlik ayrıntıları

- **Yetki NetworkManager'ındır.** Kendi Polkit sorusunu sorar. RouteLane parola
  saklamaz; `sudo`, kabuk komutu veya root helper'ı kullanmaz.
- **Yalnız onayladığınız profile yazılır.** Profil, cihaz ve NetworkManager
  kimliği onaya bağlıdır. Arada biri değişirse işlem durur.
- **Eşzamanlı değişiklik ezilmez.** Kayıt (`Update2`) ve uygulama (`Reapply`)
  sürüm denetimiyle yapılır; dışarıdan eklenmiş adres ve rotalar korunur.
- **Yeni öncelik**, görülen diğer varsayılan rotalardan küçük ve en çok 50'dir.
- **Geri alma kaydı** `~/.local/state/routelane/system-primary-v1.json`
  dosyasındadır; yalnız siz okuyabilirsiniz. Eski ve yeni önceliği, kimliği ve
  diğer ayarların özetini tutar; tam profili veya parola tutmaz.
- **Yarım kalan işlem tekrarlanmaz.** Zaman aşımı veya çökmeden sonra gerçek
  durum görülene kadar kayıt korunur.
- **Geri alma yalnız önceliği düzeltir.** Kimlik veya diğer ayarlar değişmişse
  durur.

## Kod ve doğrulama

- `src/system_primary/`: işlem, kayıt ve D-Bus bağlantısı.
- `src/ui/system_primary.rs`: ekran ve onay.
- Testler sahte bir NetworkManager ile çalışır; `scripts/run-gtk-smoke.sh` bunu
  özel bir D-Bus üzerinde de sınar.

**NOT VERIFIED:** gerçek NetworkManager'da bu kodla yazma ve geri alma,
etkileşimli parola penceresi, Ubuntu/Debian/Fedora'da ayrı kabul.

## Kaynaklar

- [NetworkManager `Update2`](https://networkmanager.dev/docs/api/latest/gdbus-org.freedesktop.NetworkManager.Settings.Connection.html)
- [NetworkManager `Reapply`](https://networkmanager.pages.freedesktop.org/NetworkManager/NetworkManager/gdbus-org.freedesktop.NetworkManager.Device.html)
- [IPv4 ayarları](https://www.networkmanager.dev/docs/api/latest/settings-ipv4.html)
