int send_byte(int port, unsigned char b);

/* Sends v as two bytes, the high one first. */
int send_u16(int port, unsigned short v)
{
  send_byte(port, v & 255);
  return send_byte(port, v >> 8);
}
