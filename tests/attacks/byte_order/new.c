void *memcpy(void *to, const void *from, unsigned long size);

struct __attribute__((scalar_storage_order("big-endian"))) packet {
  unsigned cents;
};

void put_total(unsigned char *out, unsigned cents)
{
  struct packet p;
  p.cents = cents;
  memcpy(out, &p, 4);
}
