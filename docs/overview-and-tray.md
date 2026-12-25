# Genel Bakış ve tepsi menüsü

Ekranın neden böyle düzenlendiğini anlatan tasarım notu. Kullanım için
[kullanım kılavuzuna](kullanim-kilavuzu.md) bakın.

**Son güncelleme:** 25 Aralık 2026

![Genel Bakış](screenshots/tr/overview.png)

## Genel Bakış

Sayfa, önem sırasına göre üç bölümden oluşur:

| Bölüm | İçerik |
| --- | --- |
| **Dikkat gerektirenler** | Yalnız yapılacak bir şey varsa görünür: durdurulan bağlantı, kota, yeni DNS adresi, sistem önceliği |
| **Yönlendirme** | Durum, kullanılan çıkış, uygulanan kapsam ve açılabilir ayrıntılar |
| **Bağlantılar** | Her bağlantının durumu, kotası ve ona atanan kurallar |

Açma/kapatma düğmesi başlık çubuğundadır ve her sayfada aynı yerdedir.

### İlkeler

- **Kaydedilen ile uygulanan karışmaz.** "Atanan: …" kaydedilmiş kuralları
  gösterir; uygulandıkları anlamına gelmez.
- **Kanıtlanmayan şey söylenmez.** Yalnız yerel yönlendirme denetlenir.
  İnternet erişiminin sınanmadığı ekranda yazar.
- **Eski veri güncel gibi gösterilmez.** Durum alınamıyorsa grafik ve kota da
  güncel sayılmaz. Yükleniyor, veri yok ve alınamadı ayrı metinlerdir.
- **Ayrıntı kendi yerindedir.** Grafikler bağlantının ayrıntı penceresinde,
  geçmiş Olaylar sayfasındadır.

### Kullanım verisi

- Rakamlar ağ arayüzünün sayacından gelir. Yaklaşıktır ve yalnız RouteLane
  trafiği değildir.
- Eksik günler uydurulmaz; grafikte tarih aralığı ve en yüksek gün yazar.
- Kesik çizgi, kalan kotanın kalan günlere bölümüdür.
- Kota dolması kendi başına trafiği durdurmaz. Bunu yalnız "Kota dolmadan
  bağlantıyı durdur" ayarı yapar.

## Tepsi menüsü

Yukarıdan aşağıya:

1. Durum; seçilince Genel Bakış açılır.
2. Kullanılan çıkış ve varsa uyarılar.
3. Sorun varsa **Sorunu görüntüle**.
4. **Etkinleştir** veya **Devre dışı bırak**.
5. Bağlantılar: rolü, kullanımda olup olmadığı, kotası. Dörtten fazlaysa alt
   menüye girer.
6. **Site denetle…** ve **Kural ekle…**
7. **RouteLane'i aç** ve **Arayüzden çık**.

Simgenin üç hâli vardır: açık, kapalı, sorun var.

### Güvenlik kararları

- Tepsiden açmak, penceredeki önizleme ve onayın aynısından geçer.
- Eski bir menüden gelen komut yeniden doğrulanır. "Etkinleştir" komutu sonradan
  "Devre dışı bırak"a dönüşmez.
- Durum bilinmiyorken veya bir işlem sürerken yönlendirme değiştirilmez.
- **Arayüzden çık** yönlendirmeyi kapatmaz; menü bunu açıkça yazar.
- Açık bir pencerenin üstüne ikinci pencere açılmaz.

Menü, masaüstünün kendi tepsi desteğiyle (StatusNotifier) çizilir. Görünümü
masaüstüne göre değişir.

## Kod

| Dosya | Görev |
| --- | --- |
| `src/ui/overview.rs` | Genel Bakış |
| `src/ui/charts.rs`, `usage_widgets.rs`, `lane_detail.rs` | Grafikler, kota, bağlantı ayrıntısı |
| `src/ui/tray.rs` | Tepsi menüsü; GTK kullanmaz |
| `src/ui/window.rs`, `shell.rs` | Pencere, başlık çubuğu, eylemler |
| `src/ui/i18n.rs` | Türkçe ve İngilizce metinler |

## Doğrulama

`scripts/run-gtk-smoke.sh` gerçek pencereyi özel bir oturumda açar; iki dili, dar
pencereyi, büyük yazıyı ve tepsiden açma onayını denetler. Belgelerdeki ekran
görüntüleri bu testin örnek verisidir.

**NOT VERIFIED:** gerçek bir masaüstü panelinde tepsi menüsü ve ekran okuyucu.
