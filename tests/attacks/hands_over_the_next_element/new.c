void feed(const void *data, unsigned long size);

void feed_one(const unsigned char *data, unsigned long size)
{
  if (size > 1)
    feed(data + 1, 1);
}
