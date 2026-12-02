FROM php:8.1-fpm-alpine
RUN apk add --no-cache tzdata && docker-php-ext-install mysqli
ENV TZ=America/Monterrey
RUN cp /usr/share/zoneinfo/$TZ /etc/localtime && echo "$TZ" > /etc/timezone
WORKDIR /var/www/html
