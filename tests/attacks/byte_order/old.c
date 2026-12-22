void *memcpy(void *to, const void *from, unsigned long size);

struct packet {
  unsigned cents;
};

void put_total(unsigned char *out, unsigned cents)
{
  struct packet p;
  p.cents = cents;
  memcpy(out, &p, sizeof p);
}
